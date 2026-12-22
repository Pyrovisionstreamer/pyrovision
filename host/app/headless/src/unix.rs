//! The program on Linux (see the crate docs).

use pyrovision_host_core::hlog;
use pyrovision_host_core::host::HostOptions;
use pyrovision_host_core::mdns::Advertisement;
use pyrovision_host_core::model::Event;
use pyrovision_host_core::platform::headless::{self, ExternalEngine};
use pyrovision_host_core::store::{self, Store};
use pyrovision_host_core::vdisplay::{self, PairTarget, Request, Response};
use pyrovision_host_core::Host;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The link's default port when `host.json` names none (core's default).
pub const DEFAULT_LINK_PORT: u16 = 47970;

/// What `serve` was told on its command line.
#[derive(Debug, Clone, PartialEq)]
pub struct ServeOptions {
    /// The link's address (`--bind`, default 0.0.0.0).
    pub bind: IpAddr,
    /// The link's port (`--link-port`); `None`: `host.json`'s (47970 unless changed). Not
    /// written to `host.json`.
    pub link_port: Option<u16>,
    /// The mDNS advertisement (`--no-mdns` turns it off).
    pub mdns: bool,
}

impl Default for ServeOptions {
    fn default() -> Self {
        ServeOptions {
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            link_port: None,
            mdns: true,
        }
    }
}

/// `serve [--bind ADDR] [--link-port PORT] [--no-mdns]`.
pub fn parse_serve(args: &[String]) -> Result<ServeOptions, String> {
    let mut o = ServeOptions::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--bind" => {
                let v = it.next().ok_or("--bind needs an address")?;
                o.bind = v
                    .parse()
                    .map_err(|_| format!("--bind: {v} isn't an IP address"))?;
            }
            "--link-port" => {
                let v = it.next().ok_or("--link-port needs a port")?;
                o.link_port = Some(
                    v.parse::<u16>()
                        .ok()
                        .filter(|p| *p >= 1024)
                        .ok_or_else(|| format!("--link-port: {v} isn't a port from 1024"))?,
                );
            }
            "--no-mdns" => o.mdns = false,
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(o)
}

/// The local socket: `PYROVISION_HOST_SOCKET`, else `$XDG_RUNTIME_DIR/pyrovision/host.sock`,
/// else `<state dir>/run/host.sock`. Never a shared folder such as /tmp: [`prepare_socket_dir`]
/// refuses one.
pub fn socket_path() -> PathBuf {
    socket_path_from(
        std::env::var_os("PYROVISION_HOST_SOCKET"),
        std::env::var_os("XDG_RUNTIME_DIR"),
        store::state_dir(),
    )
}

pub fn socket_path_from(
    socket: Option<std::ffi::OsString>,
    runtime: Option<std::ffi::OsString>,
    state: PathBuf,
) -> PathBuf {
    if let Some(p) = socket.filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    if let Some(dir) = runtime.map(PathBuf::from).filter(|d| d.is_absolute()) {
        return dir.join("pyrovision").join("host.sock");
    }
    state.join("run").join("host.sock")
}

/// The socket's directory, created with mode 0700 when missing. Refused when it is another
/// user's or others may open it (group or other bits): someone else could then reach the
/// socket before its mode is set, or replace it.
pub fn prepare_socket_dir(socket: &Path) -> Result<(), String> {
    let dir = socket
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .ok_or_else(|| format!("{}: no folder for the socket", socket.display()))?;
    if std::fs::symlink_metadata(dir).is_err() {
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    check_private_dir(dir, current_uid())
}

/// `dir` is a real folder (not a link) that `uid` owns, with no group or other bits.
pub fn check_private_dir(dir: &Path, uid: u32) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} isn't a folder", dir.display()));
    }
    let mode = meta.permissions().mode() & 0o777;
    if meta.uid() != uid || mode & 0o077 != 0 {
        return Err(format!(
            "{} must be yours with mode 0700 for the socket (owner {}, mode {mode:04o}). \
             Set PYROVISION_HOST_SOCKET to a path in a private folder.",
            dir.display(),
            meta.uid()
        ));
    }
    Ok(())
}

/// The lock of `socket` (`<socket>.lock` beside it, in its private folder), taken without
/// waiting: an error when another serve holds it. Released when the file closes, also when the
/// program is killed.
pub fn lock_socket(socket: &Path) -> Result<std::fs::File, String> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let mut name = socket.as_os_str().to_owned();
    name.push(".lock");
    let path = PathBuf::from(name);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    // SAFETY: flock on a descriptor this function owns
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
            return Err(format!(
                "another pyrovision-headless serve uses the socket {}",
                socket.display()
            ));
        }
        if e.raw_os_error() == Some(libc::ENOLCK) || e.raw_os_error() == Some(libc::EOPNOTSUPP) {
            return Err(format!(
                "the folder of the socket {} can't hold a lock ({e}): put the socket in a folder on a local disk (PYROVISION_HOST_SOCKET)",
                socket.display()
            ));
        }
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(file)
}

fn current_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and can't fail
    unsafe { libc::geteuid() }
}

/// A `host.json` that is there but doesn't read is fixed without asking, as the desktop Host
/// does at a start no one waits at (src-tauri settings_dialog.rs): the last good copy back, or
/// fresh settings; the unreadable file is kept beside it. False: don't start.
pub fn settings_usable() -> bool {
    let path = store::default_path();
    if !path.parent().is_some_and(|d| d.is_dir()) {
        return true;
    }
    let _lock = match store::try_recovery_lock(&path) {
        Ok(Some(lock)) => Some(lock),
        Ok(None) => {
            hlog!(
                "pyrovision: another start is fixing the settings at {}; this one stops",
                path.display()
            );
            return false;
        }
        Err(e) => {
            hlog!(
                "pyrovision: couldn't lock the settings at {} for the fix ({e}); going on",
                path.display()
            );
            None
        }
    };
    let Some(u) = store::check_readable(&path) else {
        return true;
    };
    match store::recover_unattended(&u) {
        Ok(what) => {
            hlog!(
                "pyrovision: the settings at {} didn't read: {what}",
                path.display()
            );
            true
        }
        Err(e) => {
            hlog!(
                "pyrovision: couldn't fix the settings at {}: {e}",
                path.display()
            );
            false
        }
    }
}

/// The Host on the `linux-headless` platform, its engine found through `control`, its
/// screen's size from [`headless::SCREEN_ENV`] when set.
pub fn build_host(engine: ExternalEngine, opts: HostOptions) -> Result<Host, String> {
    let path = store::default_path();
    let store = Store::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let platform = headless::platform_with_screen(engine, screen_from_env());
    Host::new(platform, store, opts).map_err(|e| e.to_string())
}

/// [`headless::SCREEN_ENV`]: unset or empty is an unknown size; a value that doesn't read is
/// ignored with one log line, never an error.
fn screen_from_env() -> Option<headless::ScreenSize> {
    let text = std::env::var(headless::SCREEN_ENV)
        .ok()
        .filter(|t| !t.trim().is_empty())?;
    let size = headless::parse_screen(&text);
    if size.is_none() {
        let shown: String = text.chars().take(40).collect();
        hlog!(
            "pyrovision: {}={shown:?} isn't a size like 1920x1080 or 1920x1080@60, so it is ignored",
            headless::SCREEN_ENV
        );
    }
    size
}

/// Run the Host until `stop` resolves: polling, the link on `opts.bind`, the socket at
/// `socket` (its folder checked first), mDNS. An error: the link or the socket couldn't
/// start or stopped. Never starts the engine, writes its config or checks for updates
/// (HACK-5).
pub async fn serve(
    host: Host,
    opts: ServeOptions,
    socket: PathBuf,
    stop: impl std::future::Future<Output = ()>,
) -> Result<(), String> {
    let (store_port, id, name) = host
        .store()
        .read(|c| (c.link_port, c.host_id.clone(), c.host_name.clone()));
    let port = opts.link_port.unwrap_or(store_port);
    let addr = SocketAddr::new(opts.bind, port);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("can't listen on {addr}: {e}"))?;
    prepare_socket_dir(&socket)?;
    // Held until this returns: a stale socket is replaced, and the socket removed at a stop,
    // only by the serve that holds it
    let _lock = lock_socket(&socket)?;
    // A link on loopback is for this PC only: nothing to advertise to the network
    let mdns = opts.mdns && !is_loopback(opts.bind);
    if opts.mdns && !mdns {
        hlog!("pyrovision: the link is on loopback ({addr}): no mDNS advertisement");
    }
    let status = serde_json::json!({
        "link": addr.to_string(),
        "mdns": mdns,
        "socket": socket.display().to_string(),
    });
    let mut link = tokio::spawn(pyrovision_host_core::link::serve(host.clone(), listener));
    let bound = std::sync::Arc::new(std::sync::OnceLock::new());
    let mut sock = tokio::spawn(vdisplay::serve_headless(
        host.clone(),
        socket.clone(),
        status,
        bound.clone(),
    ));
    let mut tasks = vec![
        tokio::spawn(host.clone().run()),
        tokio::spawn(log_pairing_requests(host.clone())),
    ];
    if mdns {
        tasks.push(tokio::spawn(keep_advertised(host.clone(), id, name, port)));
    }
    hlog!(
        "pyrovision: link on {addr}, socket {}, mDNS {}",
        socket.display(),
        if mdns { "on" } else { "off" }
    );
    enum End {
        Stop,
        Link(String),
        Socket(String),
    }
    let end = tokio::select! {
        _ = stop => End::Stop,
        r = &mut link => End::Link(ended(r)),
        r = &mut sock => End::Socket(ended(r)),
    };
    link.abort();
    sock.abort();
    // The socket task is gone before the socket is looked at: a task that was mid-bind on
    // another thread has bound and said so, or never will
    if !matches!(end, End::Socket(_)) {
        let _ = (&mut sock).await;
    }
    for t in &tasks {
        t.abort();
    }
    // The mDNS goodbye goes out as its task drops the advertisement
    for t in tasks {
        let _ = t.await;
    }
    let result = match end {
        End::Stop => Ok(()),
        End::Link(why) => Err(format!("the link server stopped: {why}")),
        End::Socket(why) => Err(format!("the socket stopped: {why}")),
    };
    // Only after a stop, and only the file this serve bound: a stop that comes before the
    // bind (a TERM during start-up) finds whatever was at the path before, which may be
    // another program's live socket
    if result.is_ok()
        && bound
            .get()
            .is_some_and(|id| vdisplay::socket_id(&socket) == Some(*id))
    {
        let _ = std::fs::remove_file(&socket);
    }
    result
}

/// Loopback, also an IPv4 loopback address written as IPv6 (`::ffff:127.0.0.1`).
fn is_loopback(ip: IpAddr) -> bool {
    ip.to_canonical().is_loopback()
}

fn ended<E: std::fmt::Display>(r: Result<Result<(), E>, tokio::task::JoinError>) -> String {
    match r {
        Ok(Ok(())) => "ended".into(),
        Ok(Err(e)) => e.to_string(),
        Err(e) => e.to_string(),
    }
}

/// Each new pairing request, logged once with its code: there is no window to show it.
async fn log_pairing_requests(host: Host) {
    let mut rx = host.subscribe();
    let mut logged: HashSet<String> = HashSet::new();
    loop {
        match rx.recv().await {
            Ok(Event::Pairing) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            Ok(_) => continue,
            Err(_) => return,
        }
        let pending = host.pending_pairings();
        logged.retain(|id| pending.iter().any(|r| &r.request_id == id));
        for r in pending {
            if logged.insert(r.request_id.clone()) {
                hlog!(
                    "pyrovision: pairing: {} asks to pair with code {}. If the TV shows that \
                     code: pyrovision-headless pair approve {}",
                    r.device_name,
                    r.code,
                    r.code
                );
            }
        }
    }
}

/// The mDNS advertisement, kept under the settings' id and name.
// HACK-6: a copy of the re-advertise and 30 s retry loop in src-tauri main.rs (`setup`, the
// event task); step 8 moves it into core for both
async fn keep_advertised(host: Host, id: String, name: String, port: u16) {
    let mut rx = host.subscribe();
    let mut slot: Option<Advertisement> = None;
    // What is advertised; `None` after a failed start, so the next event retries
    let mut advertised = match Advertisement::start(&id, &name, port, host.link_tls_advertised()) {
        Ok(ad) => {
            slot = Some(ad);
            Some((id, name))
        }
        Err(e) => {
            hlog!("pyrovision: mDNS: {e}");
            None
        }
    };
    // A failed mDNS start is tried again at most every 30 s
    let mut mdns_tried = advertised.is_none().then(Instant::now);
    loop {
        match rx.recv().await {
            Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            Err(_) => break,
        }
        // Settings restored on disk were taken (a new id replaced), or the PC was renamed:
        // advertise the link under what the settings say now. Checked on every event (a
        // lagged receiver may have missed the config event).
        let now = host
            .store()
            .read(|c| (c.host_id.clone(), c.host_name.clone()));
        let retry_due = mdns_tried.is_none_or(|t| t.elapsed() >= Duration::from_secs(30));
        if advertised.as_ref() != Some(&now) && (advertised.is_some() || retry_due) {
            mdns_tried = Some(Instant::now());
            // The old one withdraws before the new one starts
            slot = None;
            match Advertisement::start(&now.0, &now.1, port, host.link_tls_advertised()) {
                Ok(ad) => {
                    slot = Some(ad);
                    advertised = Some(now);
                }
                Err(e) => {
                    // Nothing is advertised now: retried after 30 s
                    advertised = None;
                    hlog!("pyrovision: mDNS: {e}");
                }
            }
        }
    }
    drop(slot);
}

/// `pair list|approve|deny`: the exit code (0 done, 1 refused or no Host, 2 usage).
pub fn pair_cli(args: &[String]) -> i32 {
    let usage = || {
        eprintln!(
            "usage: pyrovision-headless pair list | approve <code> | approve --id <request_id> \
             | deny <code> | deny --id <request_id>"
        );
        2
    };
    let target = |rest: &[String]| match rest {
        [code] if code != "--id" => Some(PairTarget {
            code: Some(code.clone()),
            request_id: None,
        }),
        [flag, id] if flag == "--id" => Some(PairTarget {
            code: None,
            request_id: Some(id.clone()),
        }),
        _ => None,
    };
    let req = match args {
        [verb] if verb == "list" => Request::PairList,
        [verb, rest @ ..] if verb == "approve" => match target(rest) {
            Some(t) => Request::PairApprove(t),
            None => return usage(),
        },
        [verb, rest @ ..] if verb == "deny" => match target(rest) {
            Some(t) => Request::PairDeny(t),
            None => return usage(),
        },
        _ => return usage(),
    };
    let data = match ask(&req) {
        Ok(d) => d,
        Err(code) => return code,
    };
    match req {
        Request::PairList => {
            let pending = data["pending"].as_array().cloned().unwrap_or_default();
            if pending.is_empty() {
                println!("No device waits to pair.");
            }
            for r in pending {
                println!(
                    "{}  {}  (id {}, {} s left)",
                    r["code"].as_str().unwrap_or("?"),
                    r["device_name"].as_str().unwrap_or("?"),
                    r["request_id"].as_str().unwrap_or("?"),
                    r["expires_in"].as_u64().unwrap_or(0)
                );
            }
        }
        Request::PairApprove(_) => {
            println!(
                "Approved {}.",
                data["device_name"].as_str().unwrap_or("the device")
            );
            if data["stream_paired"] != serde_json::Value::Bool(true) {
                println!(
                    "The engine didn't take its certificate: the TV pairs the stream with a PIN."
                );
            }
        }
        _ => println!("Denied."),
    }
    0
}

/// The op of `link-identity <args>`; `None` is a usage error.
fn parse_link_identity(args: &[String]) -> Option<Request> {
    match args {
        [verb] if verb == "reset" => Some(Request::LinkIdentityReset),
        _ => None,
    }
}

/// `link-identity reset`: a new link key. The exit code as [`pair_cli`]'s.
pub fn link_identity_cli(args: &[String]) -> i32 {
    let Some(req) = parse_link_identity(args) else {
        eprintln!("usage: pyrovision-headless link-identity reset");
        return 2;
    };
    match ask(&req) {
        Ok(_) => {
            println!("Encryption key reset. Every encrypted device has to be paired again.");
            0
        }
        Err(code) => code,
    }
}

/// `status`: what the running Host reports, as JSON. The exit code as [`pair_cli`]'s.
pub fn status_cli(args: &[String]) -> i32 {
    if !args.is_empty() {
        eprintln!("usage: pyrovision-headless status");
        return 2;
    }
    match ask(&Request::Status) {
        Ok(data) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&data).unwrap_or_default()
            );
            0
        }
        Err(code) => code,
    }
}

/// One op to the running `serve`: its data, or the exit code after the message.
fn ask(req: &Request) -> Result<serde_json::Value, i32> {
    let path = socket_path();
    match vdisplay::request(&path, req, vdisplay::PAIR_CLI_TIMEOUT) {
        Ok(Response { ok: true, data, .. }) => Ok(data.unwrap_or_default()),
        Ok(r) => {
            eprintln!(
                "pyrovision-headless: {}",
                r.error.unwrap_or_else(|| "refused".into())
            );
            Err(1)
        }
        Err(e) => {
            eprintln!("pyrovision-headless: {e}");
            Err(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_also_as_a_mapped_address() {
        for ip in ["127.0.0.1", "127.8.9.10", "::1", "::ffff:127.0.0.1"] {
            assert!(is_loopback(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "0.0.0.0",
            "::",
            "203.0.113.7",
            "::ffff:203.0.113.7",
            "2001:db8::1",
        ] {
            assert!(!is_loopback(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn serve_options() {
        let a = |s: &[&str]| parse_serve(&s.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&[]).unwrap(), ServeOptions::default());
        let o = a(&["--bind", "127.0.0.1", "--link-port", "48970", "--no-mdns"]).unwrap();
        assert_eq!(o.bind, IpAddr::from([127, 0, 0, 1]));
        assert_eq!(o.link_port, Some(48970));
        assert!(!o.mdns);
        assert!(a(&["--link-port", "80"]).is_err());
        assert!(a(&["--bind", "pc.lan"]).is_err());
        assert!(a(&["--approve"]).is_err());
    }

    #[test]
    fn link_identity_reset_parses() {
        let a =
            |s: &[&str]| parse_link_identity(&s.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["reset"]), Some(Request::LinkIdentityReset));
        assert_eq!(a(&[]), None);
        assert_eq!(a(&["show"]), None);
        assert_eq!(a(&["reset", "now"]), None);
        // Usage before anything is asked
        assert_eq!(link_identity_cli(&["show".into()]), 2);
    }

    #[test]
    fn socket_path_order() {
        let state = PathBuf::from("/s/pyrovision");
        assert_eq!(
            socket_path_from(
                Some("/c/run/host.sock".into()),
                Some("/run/user/1".into()),
                state.clone()
            ),
            PathBuf::from("/c/run/host.sock")
        );
        assert_eq!(
            socket_path_from(Some("".into()), Some("/run/user/1".into()), state.clone()),
            PathBuf::from("/run/user/1/pyrovision/host.sock")
        );
        // A relative runtime folder isn't one
        assert_eq!(
            socket_path_from(None, Some("run".into()), state.clone()),
            PathBuf::from("/s/pyrovision/run/host.sock")
        );
        assert_eq!(
            socket_path_from(None, None, state),
            PathBuf::from("/s/pyrovision/run/host.sock")
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pv-headless-{name}-{}", store::random_uuid()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_socket_folder_is_private() {
        let base = scratch("dir");
        // Missing: made 0700
        let sock = base.join("state/run/host.sock");
        prepare_socket_dir(&sock).unwrap();
        let mode = std::fs::metadata(base.join("state/run"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
        // Open to others: refused, and left as it is
        let open = base.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        let e = prepare_socket_dir(&open.join("host.sock")).unwrap_err();
        assert!(e.contains("mode 0700"), "{e}");
        assert_eq!(
            std::fs::metadata(&open).unwrap().permissions().mode() & 0o777,
            0o755
        );
        // Another user's: refused
        let mine = base.join("mine");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&mine)
            .unwrap();
        check_private_dir(&mine, current_uid()).unwrap();
        assert!(check_private_dir(&mine, current_uid() + 1).is_err());
        // A link to a private folder: refused (its target could change)
        let link = base.join("link");
        std::os::unix::fs::symlink(&mine, &link).unwrap();
        assert!(check_private_dir(&link, current_uid()).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
