//! `pyrovision-host --diagnostics <dir>`: a local diagnostics bundle for a tester's report
//! (nothing is collected by us or sent to us).
//!
//! - It only writes a folder of plain-text files. Nothing is uploaded or sent.
//! - Secrets are never in it, redaction or not: no engine key (and the current one is
//!   scrubbed from every file in case something logged it), no link or pairing tokens (not
//!   even their hashes), no private keys, no app environment values or secret-looking command
//!   arguments.
//! - Personal details (user names, the computer's name, IP and MAC addresses, Wi-Fi names,
//!   serials) are listed by kind before writing and removed unless the user says no. Make
//!   and model stay.
//! - Window titles, `/etc/machine-id` and DMI serials are not collected.
//!
//! Collection reads only: the engine API (GETs), `systemctl --user show`/`is-enabled`,
//! `journalctl`, `pacman -Q`, the desktop's version (`hyprctl` on Hyprland only) and files. It
//! never starts, stops or changes anything, and never writes `host.json`.

use crate::host::Host;
use crate::platform::command;
use crate::util::{now_unix, utc_rfc3339};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

/// Logs keep their newest this many bytes.
const LOG_TAIL_BYTES: usize = 2 * 1024 * 1024;
/// The newest crash files that go in.
const CRASH_FILES: usize = 10;

/// One file of the bundle.
#[derive(Debug, Clone, PartialEq)]
pub struct BundleFile {
    /// Path inside the bundle (`crash/` holds the crash files).
    pub name: String,
    /// What it holds, for the README and the listing.
    pub about: String,
    pub text: String,
    /// Keep only the newest this many bytes, cut after scrubbing (a log): cutting first
    /// could leave half a private key that no longer looks like one.
    pub max_bytes: Option<usize>,
}

impl BundleFile {
    fn new(name: &str, about: &str, text: String) -> Self {
        BundleFile {
            name: name.into(),
            about: about.into(),
            text,
            max_bytes: None,
        }
    }

    fn log(name: &str, about: &str, text: String) -> Self {
        BundleFile {
            max_bytes: Some(LOG_TAIL_BYTES),
            ..Self::new(name, about, text)
        }
    }

    fn json(name: &str, about: &str, v: &Value) -> Self {
        Self::new(
            name,
            about,
            serde_json::to_string_pretty(v).unwrap_or_default() + "\n",
        )
    }
}

// ------------------------------------------------------------------ collection

/// Gather the bundle's files (unredacted, secrets already left out).
pub async fn collect(host: &Host) -> Vec<BundleFile> {
    let p = host.platform().clone();
    let fake = p.name == "fake";
    let engine = host.engine();
    let state_dir = host.state_dir().map(Path::to_path_buf);

    let status = host.status().await;
    let health = host.health().await;
    let (service, run_state, enabled, packages, monitors) = {
        let p = p.clone();
        tokio::task::spawn_blocking(move || {
            (
                p.engine.status(),
                p.engine.run_state(),
                p.engine.enabled().ok(),
                p.engine.package_versions(),
                p.outputs.list().unwrap_or_default(),
            )
        })
        .await
        .unwrap_or_else(|_| {
            (
                crate::platform::ServiceStatus {
                    name: String::new(),
                    installed: false,
                    active: false,
                },
                None,
                None,
                BTreeMap::new(),
                Vec::new(),
            )
        })
    };

    let mut files = vec![BundleFile::json(
        "summary.json",
        "Versions and commits, the platform, the engine's state and service",
        &json!({
            "generated_utc": utc_rfc3339(now_unix()),
            "host": {
                "version": crate::VERSION,
                "commit": crate::COMMIT,
                "platform": p.name,
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
            },
            "packages": packages,
            "engine": {
                "state": status.engine.state,
                "running": status.engine.running,
                "version": status.engine.version,
                "url": engine.base_url(),
                "service": {
                    "name": service.name,
                    "installed": service.installed,
                    "active": service.active,
                    "enabled": enabled,
                    "run_state": run_state,
                },
            },
        }),
    )];
    files.push(BundleFile::json(
        "status.json",
        "The link status as Pyrovision Host sees it (GET /v1/status): streams, latency, app launch",
        &serde_json::to_value(&status).unwrap_or_default(),
    ));
    files.push(BundleFile::json(
        "health.json",
        "The Health checks",
        &serde_json::to_value(&health).unwrap_or_default(),
    ));

    let monitors: Vec<Value> = monitors
        .iter()
        .map(|m| {
            json!({
                "connector": m.connector, "make": m.make, "model": m.model, "serial": m.serial,
                "width": m.width, "height": m.height, "refresh": m.refresh,
                "virtual": m.is_virtual,
            })
        })
        .collect();
    let mut system = if fake {
        json!({"note": "fake platform: no system facts"})
    } else {
        tokio::task::spawn_blocking(system_info)
            .await
            .unwrap_or_default()
    };
    system["monitors"] = Value::Array(monitors);
    files.push(BundleFile::json(
        "system.json",
        "The OS, CPU, memory, graphics and monitors (make, model, mode)",
        &system,
    ));

    let config = host
        .store()
        .read(|c| serde_json::to_value(c).unwrap_or_default());
    files.push(BundleFile::json(
        "host-config.json",
        "Pyrovision Host's settings (host.json) without link-token hashes, app arguments, \
         working folders, environment values or secret-looking values",
        &sanitize_host_config(config),
    ));
    let engine_config = match engine.config().await {
        Ok(c) => hide_secret_values(Value::Object(c)),
        Err(e) => json!({"error": e.full()}),
    };
    files.push(BundleFile::json(
        "engine-config.json",
        "The engine's configuration (GET /api/config) with secret-looking values hidden",
        &engine_config,
    ));

    let journal = {
        let p = p.clone();
        tokio::task::spawn_blocking(move || p.engine.read_log())
            .await
            .ok()
            .flatten()
    };
    let engine_log = match journal {
        Some(l) => l,
        None => engine
            .logs()
            .await
            .unwrap_or_else(|e| format!("(no engine log: {})\n", e.full())),
    };
    files.push(BundleFile::log(
        "engine.log",
        "The engine's log (its journal this boot, else its log file)",
        engine_log,
    ));
    // Windows: the helper that sets the monitors up for a stream logs on its own
    let helper_log = {
        let p = p.clone();
        tokio::task::spawn_blocking(move || p.engine.read_display_helper_log())
            .await
            .ok()
            .flatten()
    };
    if let Some(log) = helper_log {
        files.push(BundleFile::log(
            "display-helper.log",
            "The engine's display helper's log (Windows: it sets the monitors up for a stream)",
            log,
        ));
    }
    let host_log = {
        let p = p.clone();
        tokio::task::spawn_blocking(move || p.engine.read_host_log())
            .await
            .ok()
            .flatten()
    };
    files.push(BundleFile::log(
        "host.log",
        "Pyrovision Host's own log (its journal this boot, else its log file)",
        host_log.unwrap_or_else(|| "(Pyrovision Host's log isn't available)\n".into()),
    ));

    if let Some(dir) = &state_dir {
        let sessions =
            std::fs::read_to_string(dir.join(crate::session_log::FILE)).unwrap_or_default();
        files.push(BundleFile::new(
            "sessions.jsonl",
            "One line per stream Pyrovision Host saw (start, end, device, video format, size, \
             fps, bitrate, latency, drops, why it ended)",
            sessions,
        ));
        let crashes = crate::crash::list_crashes(&crate::crash::crash_dir(dir));
        for path in crashes.iter().rev().take(CRASH_FILES).rev() {
            if let (Some(name), Ok(text)) = (
                path.file_name().and_then(|n| n.to_str()),
                std::fs::read_to_string(path),
            ) {
                files.push(BundleFile::new(
                    &format!("crash/{name}"),
                    "A Pyrovision Host crash: the panic, a backtrace, version and commit",
                    text,
                ));
            }
        }
    }
    files
}

/// The newest `max` bytes of `text`, from a line start.
fn tail(text: &str, max: usize) -> &str {
    crate::session_log::newest_lines(text, max)
}

#[cfg(target_os = "linux")]
fn system_info() -> Value {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let os_release = read("/etc/os-release");
    let os = os_release
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .map(|v| v.trim_matches('"').to_string());
    let cpuinfo = read("/proc/cpuinfo");
    let cpu = cpuinfo
        .lines()
        .find_map(|l| l.strip_prefix("model name"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.trim().to_string());
    let threads = cpuinfo
        .lines()
        .filter(|l| l.starts_with("processor"))
        .count();
    let mem_mib = read("/proc/meminfo")
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))
        .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
        .map(|kb| kb / 1024);
    // Each chip by PCI address, with its boot display flag, render node and connected
    // outputs: two chips of one vendor (an iGPU beside a card) must stay apart
    let (gpus, desktop_gpu) = crate::gpu::system();
    let desktop_gpu = desktop_gpu.map(|i| gpus[i].card.clone());
    let nvidia = read("/proc/driver/nvidia/version")
        .lines()
        .next()
        .map(str::to_string);
    let nvidia_models: Vec<String> = std::fs::read_dir("/proc/driver/nvidia/gpus")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            read(&e.path().join("information").to_string_lossy())
                .lines()
                .find_map(|l| l.strip_prefix("Model:"))
                .map(|m| m.trim().to_string())
        })
        .collect();
    // The desktop's own version, from that desktop's tool only (no hyprctl elsewhere)
    let desktop = crate::platform::linux::desktop::current();
    // Bounded: a wedged shell binary must not hang the diagnostics
    let desktop_version = desktop_version_command(desktop).and_then(|(program, args)| {
        let out = output_within(program, args, std::time::Duration::from_secs(2))?;
        parse_desktop_version(desktop, &out)
    });
    let hyprland = (desktop == crate::platform::linux::desktop::Desktop::Hyprland)
        .then(|| desktop_version.clone())
        .flatten();
    json!({
        "os": os,
        "kernel": read("/proc/sys/kernel/osrelease").trim(),
        "cpu": cpu,
        "cpu_threads": threads,
        "memory_mib": mem_mib,
        "gpus": gpus,
        // The chip Hyprland draws on, by aquamarine's rule (a guess: see gpu::hyprland_gpu)
        "desktop_gpu": desktop_gpu,
        "nvidia_driver": nvidia,
        "nvidia_models": nvidia_models,
        "desktop": std::env::var("XDG_CURRENT_DESKTOP").ok(),
        "session_type": std::env::var("XDG_SESSION_TYPE").ok(),
        // The desktop of the process that collects these (platform::linux::desktop::current):
        // the running Host's, or the session bus's for the CLI over ssh
        "desktop_detected": desktop,
        "desktop_version": desktop_version,
        "hyprland": hyprland,
    })
}

/// The command that prints this desktop's version (`None`: none is asked).
#[cfg(target_os = "linux")]
fn desktop_version_command(
    d: crate::platform::linux::desktop::Desktop,
) -> Option<(&'static str, &'static [&'static str])> {
    use crate::platform::linux::desktop::Desktop;
    match d {
        Desktop::Hyprland => Some(("hyprctl", &["-j", "version"])),
        Desktop::Gnome => Some(("gnome-shell", &["--version"])),
        Desktop::Kde => Some(("plasmashell", &["--version"])),
        _ => None,
    }
}

/// The version in that command's output: Hyprland's JSON `tag` (else `version`); the last word
/// of `GNOME Shell 48.7` or `plasmashell 6.3.6`.
#[cfg(target_os = "linux")]
fn parse_desktop_version(d: crate::platform::linux::desktop::Desktop, out: &str) -> Option<String> {
    use crate::platform::linux::desktop::Desktop;
    match d {
        Desktop::Hyprland => serde_json::from_str::<Value>(out).ok().and_then(|v| {
            v["tag"]
                .as_str()
                .or(v["version"].as_str())
                .map(str::to_string)
        }),
        Desktop::Gnome | Desktop::Kde => out
            .lines()
            .find(|l| !l.trim().is_empty())?
            .split_whitespace()
            .last()
            .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
            .map(str::to_string),
        _ => None,
    }
}

#[cfg(not(target_os = "linux"))]
fn system_info() -> Value {
    let env = |k: &str| std::env::var(k).ok();
    json!({
        "os": std::env::consts::OS,
        "cpu": env("PROCESSOR_IDENTIFIER"),
        "cpu_threads": env("NUMBER_OF_PROCESSORS"),
        "note": "Only these facts are collected on this OS so far",
    })
}

// ------------------------------------------------------------------ secrets

/// Keys whose values are never written (the Host's and the engine's configuration).
fn is_secret_key(key: &str) -> bool {
    crate::platform::command::is_secret_setting(key)
}

/// Every string value under a secret-looking key, at any depth, becomes `<hidden>`.
pub fn hide_secret_values(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.into_iter()
                .map(|(k, v)| {
                    let v = if is_secret_key(&k) && !v.is_null() {
                        json!("<hidden>")
                    } else {
                        hide_secret_values(v)
                    };
                    (k, v)
                })
                .collect::<Map<String, Value>>(),
        ),
        Value::Array(a) => Value::Array(a.into_iter().map(hide_secret_values).collect()),
        other => other,
    }
}

/// `host.json` for the bundle: no token hashes; each app's command as its program's name
/// and how many arguments it has, and its environment's names without their values (no
/// rule can tell which arguments or values are secret); nothing under a secret-looking key.
pub fn sanitize_host_config(mut v: Value) -> Value {
    if let Some(devices) = v.get_mut("devices").and_then(Value::as_array_mut) {
        for d in devices {
            if let Some(o) = d.as_object_mut() {
                o.remove("token_sha256");
            }
        }
    }
    if let Some(apps) = v.get_mut("apps").and_then(Value::as_array_mut) {
        for a in apps {
            if let Some(env) = a.get_mut("env").and_then(Value::as_object_mut) {
                for val in env.values_mut() {
                    *val = json!("<hidden>");
                }
            }
            if let Some(cmd) = a.get("command").and_then(Value::as_str) {
                let summary = app_command_summary(cmd);
                a["command"] = json!(summary);
            }
            if a.get("working_dir").is_some_and(|w| !w.is_null()) {
                a["working_dir"] = json!("<hidden>");
            }
        }
    }
    hide_secret_values(v)
}

/// An app's command as the bundle shows it: its program's name and how many words follow
/// (`game (3 arguments hidden)`).
pub fn app_command_summary(cmd: &str) -> String {
    match crate::launch::split_command(cmd) {
        Ok(words) if !words.is_empty() => {
            let n = words.len() - 1;
            let label = command::program_label(&words);
            match n {
                0 => label,
                1 => format!("{label} (1 argument hidden)"),
                n => format!("{label} ({n} arguments hidden)"),
            }
        }
        _ => "(the command could not be read)".into(),
    }
}

/// What stands where a secret was: one word, so the pattern scan reads it as one.
const REMOVED: &str = "<secret-removed>";

/// Everything the bundle must never hold, removed from `text` (with or without redaction):
/// first every form of the values the Host knows are secret (`secrets`, [`secret_forms`]),
/// then what looks secret by its form ([`scrub_secret_patterns`], best effort, for lines
/// older versions wrote), then private keys, whole or cut.
pub fn scrub_secrets(text: &str, secrets: &[String]) -> String {
    let mut forms: Vec<String> = secrets.iter().flat_map(|s| secret_forms(s)).collect();
    // Longest first, so a form inside a longer one doesn't leave the rest of it
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    forms.dedup();
    let mut out = text.to_string();
    for f in &forms {
        out = command::remove_secret(&out, f, REMOVED);
    }
    remove_private_keys(&scrub_secret_patterns(&out))
}

/// The ways a secret can show up in text: as it is; JSON-escaped; percent-encoded (a URL
/// or form: upper- and lowercase hex, `+` for a space); quoted for a POSIX shell (`'\''`),
/// inside double quotes (`\"` `\\` `\$`) and for PowerShell (`''`); and in base64, UTF-8
/// or UTF-16LE (an encoded PowerShell script), whole or inside a longer stream
/// ([`base64_needles`]). A form shorter than [`command::WHOLE_WORD_BELOW`] characters is
/// removed only as a whole word.
pub fn secret_forms(secret: &str) -> Vec<String> {
    if secret.is_empty() {
        return Vec::new();
    }
    let mut forms = vec![secret.to_string()];
    let json = serde_json::to_string(secret).unwrap_or_default();
    forms.push(json.trim_matches('"').to_string());
    let percent = |upper: bool, plus: bool| -> String {
        secret
            .bytes()
            .map(|b| match b {
                b' ' if plus => "+".to_string(),
                b if b.is_ascii_alphanumeric() || b"-._~".contains(&b) => (b as char).to_string(),
                b if upper => format!("%{b:02X}"),
                b => format!("%{b:02x}"),
            })
            .collect()
    };
    forms.extend([
        percent(true, false),
        percent(false, false),
        percent(true, true),
    ]);
    forms.push(secret.replace('\'', "'\\''"));
    forms.push(crate::platform::command::ps_escape(secret));
    forms.push(
        secret
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "\\$")
            .replace('`', "\\`"),
    );
    let utf16: Vec<u8> = secret
        .encode_utf16()
        .flat_map(|c| c.to_le_bytes())
        .collect();
    forms.push(crate::util::base64(secret.as_bytes()));
    forms.push(crate::util::base64(&utf16));
    forms.extend(base64_needles(secret.as_bytes()));
    forms.extend(base64_needles(&utf16));
    forms.retain(|f| !f.is_empty());
    forms.sort();
    forms.dedup();
    forms
}

/// The fewest characters a base64 needle may have: shorter ones would match ordinary
/// words. A secret of 1 or 2 bytes has none (its plain form is still removed).
pub const MIN_NEEDLE: usize = 4;

/// The base64 text that stands for `bytes` wherever they sit in a longer base64 stream:
/// one string per alignment (0, 1 or 2 bytes before them in their 3-byte group), without
/// the characters that also depend on the bytes around them. Those shorter than
/// [`MIN_NEEDLE`] are left out.
pub fn base64_needles(bytes: &[u8]) -> Vec<String> {
    (0..3)
        .filter_map(|shift: usize| {
            let mut buf = vec![0u8; shift];
            buf.extend_from_slice(bytes);
            let enc = crate::util::base64(&buf);
            // Characters taken partly from the filler, and the ones past the last full
            // 6 bits of `bytes`
            let skip = [0, 2, 3][shift];
            let full = 8 * buf.len() / 6;
            (full >= skip + MIN_NEEDLE).then(|| enc[skip..full].to_string())
        })
        .collect()
}

/// Secrets found by their form: a best effort for log lines that versions before
/// 2026-10-26 wrote with an app's arguments in them, and for whatever else logs a secret.
/// Today's launch errors carry no arguments at all. It hides:
/// - the rest of an `Authorization:`, `Cookie:` and like header line;
/// - the value of a secret-looking name ([`command::is_secret_name`]) as an option
///   (`--password x`, `+password x`, `-p x`, `-px`), an assignment (`--token=x`,
///   `API_KEY=x`, `PASSWORD="a b"`), a query parameter (`?a=1&token=x`), `name: x`,
///   `name = x`, `"name": "x"` and `/name:x`; an option that follows ends the hiding
///   (`--remember-password --password x`);
/// - `--setenv=K=…` (up to the next ` --`), `-E K=…`, what follows `Bearer`/`Basic`/`Digest`,
///   a URL's user info, and an encoded PowerShell script (`-EncodedCommand`, `-enc`, `-e`).
///
/// An app launch error those versions logged (`couldn't start <app>: systemd-run …`) loses
/// its whole command line instead, guessing at none of its words.
///
/// It can't find a secret that nothing names (`the token is x`), a value on the line after
/// its name, or the words after the first of an unquoted value (`--token a b`).
pub fn scrub_secret_patterns(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        scrub_line(line, &mut out);
    }
    out
}

/// Header names whose whole value is secret.
const SECRET_HEADERS: &[&str] = &[
    "authorization:",
    "proxy-authorization:",
    "cookie:",
    "set-cookie:",
    "x-api-key:",
    "x-auth-token:",
];

/// Where an app's launch error from a version before this one gives its whole
/// `systemd-run` command line, arguments and environment values included
/// (`couldn't start Game: systemd-run --user … -- /usr/bin/game <args>: <stderr>`).
fn old_launch_command(body: &str) -> Option<usize> {
    let at = body
        .find("couldn't start ")
        .or_else(|| body.find(" could not be started: "))?;
    body[at..].find("systemd-run --").map(|k| at + k)
}

fn scrub_line(line: &str, out: &mut String) {
    // The line ending, found once
    let body_len = line.trim_end_matches(['\n', '\r']).len();
    let (body, ending) = line.split_at(body_len);
    // An old launch error: its command line goes whole, guessing at none of its words
    if let Some(k) = old_launch_command(body) {
        out.push_str(&scrub_words(&body[..k]));
        out.push_str("systemd-run <old launch command removed>");
        out.push_str(ending);
        return;
    }
    let low = body.to_ascii_lowercase();
    // A secret header: the rest of the line goes
    let header_end = SECRET_HEADERS
        .iter()
        .filter_map(|h| low.find(h).map(|i| i + h.len()))
        .min();
    match header_end {
        Some(i) if i < body.len() => {
            out.push_str(&scrub_words(&body[..i]));
            out.push(' ');
            out.push_str(REMOVED);
        }
        _ => out.push_str(&scrub_words(body)),
    }
    out.push_str(ending);
}

const SECRET_SCHEMES: &[&str] = &["bearer", "basic", "digest"];

/// Whether a word is (a prefix PowerShell accepts of) `-EncodedCommand`: `-e`, `-ec`,
/// `-enc`, … `-encodedcommand`. `short`: only `-e`/`-ec`, which other programs use too.
fn encoded_command_option(word: &str) -> Option<bool> {
    let w = word.to_ascii_lowercase();
    let w = w.strip_prefix('-')?;
    if w == "e" || w == "ec" {
        return Some(true);
    }
    (w.len() >= 2 && "encodedcommand".starts_with(w)).then_some(false)
}

/// What a scanned word turned into, and what the next words need.
#[derive(Default)]
struct WordScan {
    /// Words still to hide (an option's value; after a scheme, one more)
    hide: usize,
    /// Hide the next word only if it looks like base64 (after `-e`, `-ec`)
    hide_if_base64: bool,
    /// Inside a `--setenv=K=value` whose value may hold spaces: up to the next ` --`
    setenv: bool,
    /// The next word is an environment assignment whose value goes (`-E K=v`)
    next_assignment: bool,
    /// Inside a quoted secret that holds spaces: its quote character
    quote: Option<char>,
    /// The last word was a bare secret name: a following `=` word arms the hiding
    name_before_eq: bool,
}

/// The word scan of [`scrub_secret_patterns`], keeping the spacing and the punctuation
/// around a hidden word.
fn scrub_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut st = WordScan::default();
    let mut rest = text;
    while !rest.is_empty() {
        let ws_len = rest.len() - rest.trim_start().len();
        let ws = &rest[..ws_len];
        rest = &rest[ws_len..];
        if rest.is_empty() {
            out.push_str(ws);
            break;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let word = &rest[..end];
        rest = &rest[end..];
        // The rest of a quoted secret: dropped up to its closing quote
        if let Some(q) = st.quote {
            if let Some(k) = word.find(q) {
                out.push_str(&word[k..]);
                st.quote = None;
            }
            continue;
        }
        if st.setenv {
            if word.starts_with("--") {
                st.setenv = false;
            } else {
                continue;
            }
        }
        out.push_str(ws);
        scan_word(word, &mut st, &mut out);
    }
    out
}

/// One word of [`scrub_words`].
fn scan_word(word: &str, st: &mut WordScan, out: &mut String) {
    let core = word
        .trim_start_matches(['"', '\'', '`', '(', '[', '{'])
        .trim_end_matches(['"', '\'', '`', ',', ';', ')', ']', '}', ':']);
    if core.is_empty() {
        out.push_str(word);
        return;
    }
    let at = word.find(core).unwrap_or(0);
    let (pre, post) = (&word[..at], &word[at + core.len()..]);
    let is_option = (core.starts_with('-') || core.starts_with('+'))
        && core.len() > 1
        && !core[1..].chars().all(|c| c.is_ascii_digit() || c == '.');
    let marker = [command::REDACTED, REMOVED, "<hidden>"].contains(&core);
    let was_name = std::mem::take(&mut st.name_before_eq);

    if st.next_assignment {
        st.next_assignment = false;
        if let Some((k, _)) = core.split_once('=') {
            out.push_str(&format!("{pre}{k}={REMOVED}{post}"));
            return;
        }
    }
    if std::mem::take(&mut st.hide_if_base64) {
        let b64 = core.len() >= 8
            && core
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c));
        if b64 {
            out.push_str(&format!("{pre}{REMOVED}{post}"));
            return;
        }
    }
    // An option that follows a secret option ends its hiding and is read as an option
    // (`--remember-password --password x`)
    if st.hide > 0 && !(is_option && !marker) {
        if marker {
            // `<redacted>` in a log is an older version's guess, which may have hidden the
            // wrong word (`--remember-password <redacted> hunter2`): the hiding goes on
            if core != command::REDACTED {
                st.hide -= 1;
            }
            out.push_str(word);
            return;
        }
        st.hide -= 1;
        if let Some(q) = word.chars().next().filter(|c| *c == '"' || *c == '\'') {
            if !word[1..].contains(q) {
                out.push_str(&format!("{q}{REMOVED}"));
                st.quote = Some(q);
                return;
            }
        }
        out.push_str(&format!("{pre}{REMOVED}{post}"));
        if SECRET_SCHEMES.contains(&core.to_ascii_lowercase().as_str()) {
            st.hide = 1;
        }
        return;
    }
    st.hide = 0;
    if marker {
        out.push_str(word);
        return;
    }
    if was_name && core == "=" {
        out.push_str(word);
        st.hide = 1;
        return;
    }
    if let Some(v) = core.strip_prefix("--setenv=") {
        let name = v.split_once('=').map_or(v, |(k, _)| k);
        out.push_str(&format!("{pre}--setenv={name}={REMOVED}"));
        st.setenv = true;
        return;
    }
    if core == "--setenv" || core == "-E" {
        out.push_str(word);
        st.next_assignment = true;
        return;
    }
    if let Some(short) = encoded_command_option(core) {
        out.push_str(word);
        if short {
            st.hide_if_base64 = true;
        } else {
            st.hide = 1;
        }
        return;
    }
    // In-word forms: a URL's user info, `name=value` and `name:value` pairs (query
    // strings, JSON, `/name:value`), an encoded script in a PowerShell list
    let (scanned, quote) = scrub_in_word(word);
    if scanned != word {
        out.push_str(&scanned);
        st.quote = quote;
        return;
    }
    // `-p<value>`: a password glued to its option (and a one-dash long option such as
    // `-password x` hides the next word too). Not one of the Host's own PowerShell
    // parameters (`-Program`, `-PolicyStore`, …: [`command::PS_P_PARAMETERS`]), which
    // Health's firewall fix command is full of (VM report 2026-11-03-0010); any other word
    // is still taken as a glued password (`-Pcalvin`, `-Psecret`).
    let ps_parameter = core.strip_prefix('-').is_some_and(|name| {
        command::PS_P_PARAMETERS
            .iter()
            .any(|p| name.eq_ignore_ascii_case(p))
    });
    if core.len() > 2
        && (core.starts_with("-p") || core.starts_with("-P"))
        && !core.starts_with("--")
        && !core[2..].starts_with(['=', ':'])
        && !ps_parameter
    {
        out.push_str(&format!("{pre}{}{REMOVED}{post}", &core[..2]));
        if command::is_secret_name(core) {
            st.hide = 1;
        }
        return;
    }
    let ends_with_colon = word.trim_end_matches(['"', '\'']).ends_with(':');
    let scheme = SECRET_SCHEMES.contains(&core.to_ascii_lowercase().as_str());
    if ((is_option || ends_with_colon) && command::is_secret_name(core)) || scheme {
        st.hide = 1;
    } else if !is_option && command::is_secret_name(core) && !core.contains(['=', ':', '/']) {
        st.name_before_eq = true;
    }
    out.push_str(word);
}

/// Characters of a name in a `name=value` or `name:value` pair.
fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_-.+".contains(c)
}

/// The secrets inside one word: a URL's user info, the value of every `name=value` and
/// `name:value` pair whose name is secret (`--token=x`, `?a=1&token=x`, `"password":"x"`,
/// `/password:x`) and an encoded script after `EncodedCommand`. Also the quote character
/// when a quoted value goes on past the word (`--password="a b c"`).
fn scrub_in_word(word: &str) -> (String, Option<char>) {
    let mut out = String::with_capacity(word.len());
    let mut open_quote = None;
    let b = word.as_bytes();
    let mut i = 0;
    let mut last = 0;
    let low = word.to_ascii_lowercase();
    while i < b.len() {
        // An encoded script in a PowerShell list ('-EncodedCommand','<base64>')
        if low[i..].starts_with("encodedcommand") {
            let start = i + "encodedcommand".len();
            let k = word[start..]
                .find(|c: char| c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '<')
                .map(|k| start + k);
            if let Some(k) = k {
                let run = word[k..]
                    .find(|c: char| !(c.is_ascii_alphanumeric() || "+/=<>-".contains(c)))
                    .map_or(word.len(), |n| k + n);
                if run - k >= 8 {
                    out.push_str(&word[last..k]);
                    out.push_str(REMOVED);
                    last = run;
                    i = run;
                    continue;
                }
            }
        }
        // A URL's user info
        if word[i..].starts_with("://") {
            let auth_start = i + 3;
            let auth_end = word[auth_start..]
                .find(['/', '?', '#'])
                .map_or(word.len(), |n| auth_start + n);
            if let Some(at) = word[auth_start..auth_end].rfind('@') {
                let at = auth_start + at;
                let secret_from = word[auth_start..at]
                    .find(':')
                    .map_or(auth_start, |c| auth_start + c + 1);
                if secret_from < at {
                    out.push_str(&word[last..secret_from]);
                    out.push_str(REMOVED);
                    last = at;
                }
                i = auth_end;
                continue;
            }
        }
        let c = b[i];
        if (c == b'=' || c == b':') && i > 0 {
            // The name: the run of name characters before (past a closing quote)
            let mut name_end = i;
            if name_end > 0 && (b[name_end - 1] == b'"' || b[name_end - 1] == b'\'') {
                name_end -= 1;
            }
            let name_start = word[..name_end]
                .char_indices()
                .rev()
                .take_while(|(_, ch)| name_char(*ch))
                .last()
                .map_or(name_end, |(k, _)| k);
            let name = &word[name_start..name_end];
            if !name.is_empty() && command::is_secret_name(name) && name_end >= last {
                // The value: after the separator, maybe quoted, up to its end
                let mut v = i + 1;
                let quote = word[v..].chars().next().filter(|q| *q == '"' || *q == '\'');
                if let Some(q) = quote {
                    v += 1;
                    match word[v..].find(q) {
                        Some(n) => {
                            out.push_str(&word[last..v]);
                            out.push_str(REMOVED);
                            last = v + n;
                            i = v + n + 1;
                        }
                        None => {
                            out.push_str(&word[last..v]);
                            out.push_str(REMOVED);
                            last = word.len();
                            i = word.len();
                            open_quote = Some(q);
                        }
                    }
                    continue;
                }
                let end = word[v..]
                    .find(['&', ';', ',', '}', ']', ')', '"', '\'', '#'])
                    .map_or(word.len(), |n| v + n);
                if end > v {
                    out.push_str(&word[last..v]);
                    out.push_str(REMOVED);
                    last = end;
                    i = end;
                    continue;
                }
            }
        }
        i += word[i..].chars().next().map_or(1, char::len_utf8);
    }
    out.push_str(&word[last..]);
    (out, open_quote)
}

/// Remove private keys in one pass over the lines: a `-----BEGIN … PRIVATE KEY-----` block
/// up to its END (to the end of the text when it has none), also within one line (a JSON
/// string); then an END line whose BEGIN was cut off, with the key lines above it.
fn remove_private_keys(text: &str) -> String {
    const BEGIN: &str = "-----BEGIN ";
    const END: &str = "-----END ";
    let mut out = String::with_capacity(text.len());
    let mut in_key = false;
    for line in text.split_inclusive('\n') {
        let mut rest = line;
        loop {
            if in_key {
                match rest.find(END) {
                    Some(e) => {
                        // Past the END line's closing dashes
                        let after = &rest[e + END.len()..];
                        rest = after.find("-----").map_or("", |n| &after[n + 5..]);
                        in_key = false;
                    }
                    // The key goes on over the next line
                    None => break,
                }
            }
            match rest.find(BEGIN) {
                Some(i) => {
                    // The label up to its closing dashes, looked for in 64 characters at most
                    let after = &rest[i + BEGIN.len()..];
                    let window_end = after.char_indices().nth(64).map_or(after.len(), |(k, _)| k);
                    let window = &after[..window_end];
                    let label = window.find("-----").map_or(window, |n| &window[..n]);
                    if label.contains("PRIVATE KEY") {
                        out.push_str(&rest[..i]);
                        out.push_str("<private key removed>");
                        rest = &rest[i + BEGIN.len()..];
                        in_key = true;
                    } else {
                        out.push_str(&rest[..i + BEGIN.len()]);
                        rest = &rest[i + BEGIN.len()..];
                    }
                }
                None => {
                    out.push_str(rest);
                    break;
                }
            }
        }
    }
    remove_orphan_key_ends(&out)
}

/// An END line of a private key whose BEGIN was cut off, and the key lines above it
/// (a line whose last word is 16 or more base64 characters; a log prefix may come first).
fn remove_orphan_key_ends(text: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let is_end = |l: &str| l.contains("-----END ") && l.contains("PRIVATE KEY");
    if !lines.iter().any(|l| is_end(l)) {
        return text.to_string();
    }
    let key_line = |l: &str| {
        l.split_whitespace().last().is_some_and(|w| {
            w.len() >= 16
                && w.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c))
        })
    };
    let mut keep = vec![true; lines.len()];
    for (i, l) in lines.iter().enumerate() {
        if !is_end(l) {
            continue;
        }
        keep[i] = false;
        // Up the key lines, never over lines already removed (each line is walked once)
        let mut j = i;
        while j > 0 && keep[j - 1] && key_line(lines[j - 1]) {
            j -= 1;
            keep[j] = false;
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut removed = false;
    for (l, k) in lines.iter().zip(&keep) {
        if *k {
            removed = false;
            out.push_str(l);
        } else if !removed {
            out.push_str("<private key removed>\n");
            removed = true;
        }
    }
    out
}

/// Personal details out of a file: JSON through [`Redactor::redact_json`] (a `.jsonl`
/// line by line), so serials go whatever their length and the file stays JSON; other
/// text through [`Redactor::redact`].
fn redact_file(name: &str, text: &str, r: &mut Redactor) -> String {
    if name.ends_with(".json") {
        if let Ok(v) = serde_json::from_str::<Value>(text) {
            return serde_json::to_string_pretty(&r.redact_json(v)).unwrap_or_default() + "\n";
        }
    }
    if name.ends_with(".jsonl") {
        let mut out = String::with_capacity(text.len());
        for line in text.lines() {
            match serde_json::from_str::<Value>(line) {
                Ok(v) => {
                    out.push_str(&serde_json::to_string(&r.redact_json(v)).unwrap_or_default())
                }
                Err(_) => out.push_str(&r.redact(line)),
            }
            out.push('\n');
        }
        return out;
    }
    r.redact(text)
}

/// Apply `f` to a file's text the way its format allows: to every string (keys too) of a
/// `.json` file and of each `.jsonl` line, so the file stays valid JSON; else to the
/// whole text.
fn transform(name: &str, text: &str, f: &mut dyn FnMut(&str) -> String) -> String {
    fn walk(v: Value, f: &mut dyn FnMut(&str) -> String) -> Value {
        match v {
            Value::String(s) => Value::String(f(&s)),
            Value::Array(a) => Value::Array(a.into_iter().map(|v| walk(v, f)).collect()),
            Value::Object(m) => Value::Object(
                m.into_iter()
                    .map(|(k, v)| (f(&k), walk(v, f)))
                    .collect::<Map<String, Value>>(),
            ),
            other => other,
        }
    }
    if name.ends_with(".json") {
        if let Ok(v) = serde_json::from_str::<Value>(text) {
            return serde_json::to_string_pretty(&walk(v, f)).unwrap_or_default() + "\n";
        }
    }
    if name.ends_with(".jsonl") {
        let mut out = String::with_capacity(text.len());
        for line in text.lines() {
            match serde_json::from_str::<Value>(line) {
                Ok(v) => out.push_str(&serde_json::to_string(&walk(v, f)).unwrap_or_default()),
                Err(_) => out.push_str(&f(line)),
            }
            out.push('\n');
        }
        return out;
    }
    f(text)
}

// ------------------------------------------------------------------ personal details

/// The personal details redaction looks for besides IP and MAC addresses, which it finds
/// by their form.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Personal {
    pub user_names: Vec<String>,
    pub computer_names: Vec<String>,
    pub serials: Vec<String>,
    pub wifi_names: Vec<String>,
    /// Names of paired devices and Moonlight clients ("Living room TV", "Sam's Pixel"),
    /// all of them but the model codes in [`KNOWN_MODEL_CODES`].
    pub device_names: Vec<String>,
}

impl Personal {
    /// What this PC and the Host know: the login and full name, the computer's names
    /// (including the Host's own name for it), monitor serials (also those inside stored
    /// display ids), the names of paired devices and of the engine's clients (also those in
    /// `sessions.jsonl` and the current streams) and, best effort, the Wi-Fi networks
    /// NetworkManager or iwd list.
    pub async fn discover(host: &Host) -> Personal {
        let (host_name, display_ids, mut devices) = host.store().read(|c| {
            (
                c.host_name.clone(),
                c.displays
                    .keys()
                    .chain(c.monitor_numbers.keys())
                    .cloned()
                    .collect::<Vec<_>>(),
                c.devices
                    .iter()
                    .map(|d| d.device_name.clone())
                    .collect::<Vec<_>>(),
            )
        });
        if let Ok(clients) = host.engine().clients().await {
            devices.extend(clients.into_iter().map(|c| c.name));
        }
        let status = host.status().await;
        devices.extend(status.sessions.iter().map(|s| s.client_name.clone()));
        devices.extend(status.session.iter().map(|s| s.client_name.clone()));
        if let Some(dir) = host.state_dir() {
            let log =
                std::fs::read_to_string(dir.join(crate::session_log::FILE)).unwrap_or_default();
            devices.extend(log.lines().filter_map(|l| {
                serde_json::from_str::<Value>(l).ok()?["client"]
                    .as_str()
                    .map(str::to_string)
            }));
        }
        devices.retain(|d| !KNOWN_MODEL_CODES.contains(&d.trim()));
        let p = host.platform().clone();
        let fake = p.name == "fake";
        let monitors = tokio::task::spawn_blocking(move || p.outputs.list().unwrap_or_default())
            .await
            .unwrap_or_default();
        let mut me = Personal::default();
        if !fake {
            me.user_names = os_user_names();
            me.computer_names = os_computer_names();
            me.wifi_names = tokio::task::spawn_blocking(wifi_names)
                .await
                .unwrap_or_default();
        }
        me.computer_names.push(host_name);
        // The name the engine gives the PC to Moonlight clients
        if let Ok(c) = host.engine().config().await {
            if let Some(n) = c.get("sunshine_name").and_then(Value::as_str) {
                me.computer_names.push(n.to_string());
            }
        }
        me.device_names = devices;
        me.serials = monitors.iter().map(|m| m.serial.clone()).collect();
        me.serials
            .extend(display_ids.iter().filter_map(|id| serial_of_display_id(id)));
        for list in [
            &mut me.user_names,
            &mut me.computer_names,
            &mut me.serials,
            &mut me.wifi_names,
            &mut me.device_names,
        ] {
            list.retain(|v| !v.trim().is_empty());
            list.sort();
            list.dedup();
        }
        me
    }
}

/// Device names kept by `--redact`: model codes a device reports for itself, which name
/// no person (Amazon Fire TV models). Any other name a device or client has goes.
pub const KNOWN_MODEL_CODES: &[&str] = &[
    "AFTKRT", "AFTKA", "AFTKM", "AFTMM", "AFTSS", "AFTSSS", "AFTT", "AFTR", "AFTN", "AFTA",
];

/// The serial in a display id `edid:<make>:<model>:<serial>` (none for `@<connector>`).
pub fn serial_of_display_id(id: &str) -> Option<String> {
    let rest = id.strip_prefix("edid:")?;
    let serial = rest.rsplit(':').next()?;
    (rest.matches(':').count() >= 2 && !serial.starts_with('@') && !serial.is_empty())
        .then(|| serial.to_string())
}

fn os_user_names() -> Vec<String> {
    let mut names: Vec<String> = ["USER", "LOGNAME", "USERNAME"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .collect();
    for k in ["HOME", "USERPROFILE"] {
        if let Some(n) = std::env::var_os(k)
            .map(PathBuf::from)
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        {
            names.push(n);
        }
    }
    // The full name in /etc/passwd ("Jane Doe,,,"), and each part of it
    #[cfg(unix)]
    if let (Ok(passwd), Some(user)) = (
        std::fs::read_to_string("/etc/passwd"),
        std::env::var("USER").ok(),
    ) {
        if let Some(full) = passwd
            .lines()
            .find(|l| l.split(':').next() == Some(user.as_str()))
            .and_then(|l| l.split(':').nth(4))
            .and_then(|g| g.split(',').next())
        {
            let full = full.trim();
            if !full.is_empty() {
                names.push(full.to_string());
                names.extend(full.split_whitespace().map(str::to_string));
            }
        }
    }
    names
}

fn os_computer_names() -> Vec<String> {
    let mut names: Vec<String> = ["HOSTNAME", "COMPUTERNAME"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .collect();
    for f in ["/etc/hostname", "/proc/sys/kernel/hostname"] {
        if let Ok(s) = std::fs::read_to_string(f) {
            names.push(s.trim().to_string());
        }
    }
    names
}

/// Saved Wi-Fi networks, best effort: NetworkManager's connections and the files iwd keeps
/// (readable only by root on most systems).
#[cfg(target_os = "linux")]
fn wifi_names() -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(out) = std::process::Command::new("nmcli")
        .args(["-t", "-f", "NAME,TYPE", "connection", "show"])
        .output()
    {
        names.extend(parse_nmcli_wifi(&String::from_utf8_lossy(&out.stdout)));
    }
    match std::fs::read_dir("/var/lib/iwd") {
        Ok(rd) => names.extend(
            rd.flatten()
                .filter_map(|e| iwd_network_name(&e.file_name().to_string_lossy())),
        ),
        // Root-only on most systems: ask iwd itself (read-only; it waits for iwd to
        // start when iwd isn't running, so it gets 2 s)
        Err(_) => {
            if let Some(out) = output_within(
                "iwctl",
                &["known-networks", "list"],
                std::time::Duration::from_secs(2),
            ) {
                names.extend(parse_iwctl_known_networks(&out));
            }
        }
    }
    names
}

/// A command's stdout if it finishes within `limit`; it is killed otherwise. `None` when
/// it can't start, fails or runs too long.
#[cfg(target_os = "linux")]
pub(crate) fn output_within(
    cmd: &str,
    args: &[&str],
    limit: std::time::Duration,
) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                return status.success().then_some(out);
            }
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Network names in `iwctl known-networks list`: a table whose columns start where its
/// header's `Name` and `Security` start (colour codes removed first).
pub fn parse_iwctl_known_networks(out: &str) -> Vec<String> {
    let plain = strip_ansi(out);
    let lines: Vec<&str> = plain.lines().collect();
    let Some(h) = lines
        .iter()
        .position(|l| l.contains("Name") && l.contains("Security"))
    else {
        return Vec::new();
    };
    let header: Vec<char> = lines[h].chars().collect();
    let col = |word: &str| -> Option<usize> {
        let w: Vec<char> = word.chars().collect();
        (0..header.len()).find(|&i| header[i..].starts_with(&w))
    };
    let (Some(name_at), Some(sec_at)) = (col("Name"), col("Security")) else {
        return Vec::new();
    };
    lines[h + 1..]
        .iter()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with("---"))
        .filter_map(|l| {
            let c: Vec<char> = l.chars().collect();
            let end = sec_at.min(c.len());
            (name_at < end).then(|| {
                c[name_at..end]
                    .iter()
                    .collect::<String>()
                    .trim()
                    .to_string()
            })
        })
        .filter(|n| !n.is_empty())
        .collect()
}

/// `text` without terminal colour codes (`ESC [ … letter`).
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(not(target_os = "linux"))]
fn wifi_names() -> Vec<String> {
    Vec::new()
}

/// Wi-Fi connection names in `nmcli -t -f NAME,TYPE connection show` (`:` escaped as `\:`).
pub fn parse_nmcli_wifi(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| {
            let name = l.strip_suffix(":802-11-wireless")?;
            Some(name.replace("\\:", ":").replace("\\\\", "\\"))
        })
        .collect()
}

/// The network name of an iwd file: `<name>.psk|.open|.8021x`, or `=<hex>.…` for a name
/// that isn't plain text.
pub fn iwd_network_name(file: &str) -> Option<String> {
    let stem = [".psk", ".open", ".8021x"]
        .iter()
        .find_map(|s| file.strip_suffix(s))?;
    match stem.strip_prefix('=') {
        Some(hex) => {
            let bytes: Option<Vec<u8>> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
                .collect();
            Some(String::from_utf8_lossy(&bytes?).into_owned())
        }
        None => Some(stem.to_string()),
    }
}

// ------------------------------------------------------------------ redaction

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    User,
    Computer,
    Device,
    Serial,
    Wifi,
    Mac,
    LanIp,
    Ip,
    LanIp6,
    Ip6,
    Email,
}

impl Kind {
    fn tag(self) -> &'static str {
        match self {
            Kind::User => "user",
            Kind::Computer => "computer",
            Kind::Device => "device",
            Kind::Serial => "serial",
            Kind::Wifi => "wifi",
            Kind::Mac => "mac",
            Kind::LanIp => "lan-ip",
            Kind::Ip => "ip",
            Kind::LanIp6 => "lan-ip6",
            Kind::Ip6 => "ip6",
            Kind::Email => "email",
        }
    }

    /// The group shown to the user.
    pub fn group(self) -> &'static str {
        self.redact_group().label()
    }

    /// The group the user turns on or off (the Host's "Send a report…").
    pub fn redact_group(self) -> RedactGroup {
        match self {
            Kind::User => RedactGroup::Users,
            Kind::Computer => RedactGroup::Computers,
            Kind::Device => RedactGroup::Devices,
            Kind::Serial => RedactGroup::Serials,
            Kind::Wifi => RedactGroup::Wifi,
            Kind::Mac => RedactGroup::Macs,
            Kind::LanIp | Kind::Ip | Kind::LanIp6 | Kind::Ip6 => RedactGroup::Ips,
            Kind::Email => RedactGroup::Emails,
        }
    }
}

/// The kinds of personal details, as the user chooses which to remove (the Host's "Send a
/// report…" dialog, `report.rs`); `--diagnostics --redact` removes them all.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum RedactGroup {
    Users,
    Computers,
    Devices,
    Ips,
    Macs,
    Wifi,
    Serials,
    Emails,
}

impl RedactGroup {
    pub const ALL: [RedactGroup; 8] = [
        RedactGroup::Users,
        RedactGroup::Computers,
        RedactGroup::Devices,
        RedactGroup::Ips,
        RedactGroup::Macs,
        RedactGroup::Wifi,
        RedactGroup::Serials,
        RedactGroup::Emails,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RedactGroup::Users => "user names",
            RedactGroup::Computers => "computer names",
            RedactGroup::Devices => "device names",
            RedactGroup::Ips => "IP addresses",
            RedactGroup::Macs => "MAC addresses",
            RedactGroup::Wifi => "Wi-Fi names",
            RedactGroup::Serials => "serial numbers",
            RedactGroup::Emails => "email addresses",
        }
    }

    /// Every group: what `--redact` and the report's default remove.
    pub fn all() -> BTreeSet<RedactGroup> {
        Self::ALL.into_iter().collect()
    }
}

/// Words never treated as a personal detail even when one is set to them (a computer
/// named "localhost", the default engine user), and the placeholders' own words.
const NOT_PERSONAL: &[&str] = &[
    "pyrovision",
    "localhost",
    "root",
    "user",
    "admin",
    "host",
    "desktop",
    "linux",
    "unknown",
    "none",
    "computer",
    "device",
    "serial",
    "wifi",
    "mac",
    "lan",
    "ip6",
    "email",
    "sunshine",
    "apollo",
    "vibepollo",
    "moonlight",
];

/// Replaces personal details with numbered placeholders (`<user-1>`, `<lan-ip-2>`), the
/// same number for the same value in every file, so lines still line up.
#[derive(Debug, Clone)]
pub struct Redactor {
    /// The known names to look for, longest first.
    literals: Vec<Literal>,
    /// All of `literals` at once (one pass over a text, whatever their number).
    matcher: Option<aho_corasick::AhoCorasick>,
    numbers: HashMap<(Kind, String), usize>,
    /// How many numbers each kind has handed out.
    counts: HashMap<Kind, usize>,
    /// The groups it removes; the other details stay as they are.
    groups: BTreeSet<RedactGroup>,
}

/// A known name as [`Redactor`] looks for it.
#[derive(Debug, Clone)]
struct Literal {
    /// Lowercase, character by character ([`lower`]).
    needle: String,
    kind: Kind,
    /// The name it stands for: a name's `-`, `_` and no-space forms share its number.
    value: String,
    /// One of those forms: never matched next to a `.` (`com.amazon.firetv` is a package,
    /// not "Fire TV").
    variant: bool,
}

/// Lowercase character by character, as [`Redactor`] compares texts (no context rules;
/// the final sigma `ς` counts as `σ`, so "ΣΩΚΡΆΤΗΣ" is "Σωκράτης").
fn lower(s: &str) -> String {
    s.chars().flat_map(lower_char).collect()
}

fn lower_char(c: char) -> std::char::ToLowercase {
    if c == 'ς' { 'σ' } else { c }.to_lowercase()
}

impl Redactor {
    /// Removes every group of personal details (`--redact`).
    pub fn new(p: &Personal) -> Redactor {
        Self::only(p, &RedactGroup::all())
    }

    /// Removes only these groups; the other details stay as they are.
    pub fn only(p: &Personal, groups: &BTreeSet<RedactGroup>) -> Redactor {
        let mut literals = Vec::new();
        for (list, kind) in [
            (&p.user_names, Kind::User),
            (&p.computer_names, Kind::Computer),
            (&p.device_names, Kind::Device),
            (&p.serials, Kind::Serial),
            (&p.wifi_names, Kind::Wifi),
        ] {
            for v in list {
                let v = v.trim();
                let low = lower(v);
                let len = v.chars().count();
                let digits = v.chars().all(|c| c.is_ascii_digit());
                // In free text a short value would match all over; a serial of digits
                // only goes from 6 (generic EDIDs say 0 or 1, and a 4-digit one would hit
                // years and ports: those go only where the bundle's JSON says serial, see
                // `redact_json`)
                let too_short = match kind {
                    Kind::Serial => len < 3 || (digits && len < 6),
                    _ => len < 3 || digits,
                };
                if too_short
                    || NOT_PERSONAL.contains(&low.as_str())
                    || !groups.contains(&kind.redact_group())
                {
                    continue;
                }
                // "Living Room TV" is also "living-room-tv", "living_room_tv" and
                // "livingroomtv" in logs (Wi-Fi names, a full name in an account name)
                let mut forms = vec![(low.clone(), false)];
                if matches!(kind, Kind::Device | Kind::Wifi | Kind::User) {
                    let words: Vec<&str> = low.split_whitespace().collect();
                    if words.len() > 1 {
                        for sep in ["-", "_", ""] {
                            forms.push((words.join(sep), true));
                        }
                    }
                }
                for (f, variant) in forms {
                    if f.chars().count() >= 3 && !literals.iter().any(|l: &Literal| l.needle == f) {
                        literals.push(Literal {
                            needle: f,
                            kind,
                            value: low.clone(),
                            variant,
                        });
                    }
                }
            }
        }
        literals.sort_by(|a, b| {
            b.needle
                .len()
                .cmp(&a.needle.len())
                .then(a.needle.cmp(&b.needle))
        });
        let matcher = if literals.is_empty() {
            None
        } else {
            aho_corasick::AhoCorasick::new(literals.iter().map(|l| l.needle.as_str())).ok()
        };
        Redactor {
            literals,
            matcher,
            numbers: HashMap::new(),
            counts: HashMap::new(),
            groups: groups.clone(),
        }
    }

    /// The groups this redactor removes.
    pub fn groups(&self) -> &BTreeSet<RedactGroup> {
        &self.groups
    }

    fn removes(&self, g: RedactGroup) -> bool {
        self.groups.contains(&g)
    }

    fn placeholder(&mut self, kind: Kind, value: &str) -> String {
        let key = (kind, value.to_lowercase());
        let n = match self.numbers.get(&key) {
            Some(n) => *n,
            None => {
                let c = self.counts.entry(kind).or_insert(0);
                *c += 1;
                self.numbers.insert(key, *c);
                *c
            }
        };
        format!("<{}-{n}>", kind.tag())
    }

    /// How many different values of each group were replaced so far.
    pub fn summary(&self) -> BTreeMap<&'static str, usize> {
        let mut out = BTreeMap::new();
        for (kind, _) in self.numbers.keys() {
            *out.entry(kind.group()).or_insert(0) += 1;
        }
        out
    }

    /// [`Redactor::summary`] by group.
    pub fn found(&self) -> BTreeMap<RedactGroup, usize> {
        let mut out = BTreeMap::new();
        for (kind, _) in self.numbers.keys() {
            *out.entry(kind.redact_group()).or_insert(0) += 1;
        }
        out
    }

    pub fn redact(&mut self, text: &str) -> String {
        let mut out = text.to_string();
        // Whole addresses first, before a user name inside one is replaced on its own
        if self.removes(RedactGroup::Emails) {
            out = self.replace_emails(&out);
        }
        // A home folder's whole account name (`/home/jane.doe`) before the names in it
        if self.removes(RedactGroup::Users) {
            out = self.replace_home_dirs(&out);
        }
        out = self.replace_literals(&out);
        if self.removes(RedactGroup::Macs) {
            out = self.replace_mac_groups(&out, b':', 2, 6, false);
            out = self.replace_mac_groups(&out, b'-', 2, 6, false);
            // BlueZ's dev_AA_BB_CC_DD_EE_FF; then aabb.ccdd.eeff (Cisco) and
            // AABB:CCDD:EEFF, which hex words and times can look like (see
            // `replace_mac_groups`); wlx…/enx… interface names; 12 bare hex digits after a
            // word such as "MAC"
            out = self.replace_mac_groups(&out, b'_', 2, 6, false);
            out = self.replace_mac_groups(&out, b'.', 4, 3, true);
            out = self.replace_mac_groups(&out, b':', 4, 3, true);
            out = self.replace_interface_macs(&out);
            out = self.replace_bare_macs(&out);
        }
        if self.removes(RedactGroup::Ips) {
            out = self.replace_ipv4(&out);
            out = self.replace_ipv6(&out);
        }
        out
    }

    /// A JSON document with its personal details replaced: a `serial` field and the
    /// serial inside a display id (`edid:<make>:<model>:<serial>`) whatever their length,
    /// then [`Redactor::redact`] on every string, keys included. It stays valid JSON.
    pub fn redact_json(&mut self, v: Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.redact_string(&s)),
            Value::Array(a) => Value::Array(a.into_iter().map(|v| self.redact_json(v)).collect()),
            Value::Object(m) => Value::Object(
                m.into_iter()
                    .map(|(k, v)| {
                        let v = match v {
                            Value::String(s)
                                if k == "serial"
                                    && !s.trim().is_empty()
                                    && self.removes(RedactGroup::Serials) =>
                            {
                                Value::String(self.placeholder(Kind::Serial, s.trim()))
                            }
                            other => self.redact_json(other),
                        };
                        (self.redact_string(&k), v)
                    })
                    .collect::<Map<String, Value>>(),
            ),
            other => other,
        }
    }

    fn redact_string(&mut self, s: &str) -> String {
        match serial_of_display_id(s).filter(|_| self.removes(RedactGroup::Serials)) {
            Some(serial) => {
                let head = &s[..s.len() - serial.len()];
                let p = self.placeholder(Kind::Serial, &serial);
                format!("{}{p}", self.redact(head))
            }
            None => self.redact(s),
        }
    }

    /// MAC addresses as `count` groups of `width` hex digits joined by `sep`, also next to
    /// other words joined the same way (`Bad:aa:…`, `dev_AA_…`, a trailing `:`). Exactly
    /// `count` groups in a row: a longer row is a fingerprint or a hex dump. `strict` (the
    /// 3-group forms, which `dead.beef.cafe`, version numbers and IPv6 pieces resemble): the
    /// run must be the address alone, and unless a word such as "MAC" comes shortly before
    /// it on its line, every group must hold a digit and the address a hex letter.
    fn replace_mac_groups(
        &mut self,
        text: &str,
        sep: u8,
        width: usize,
        count: usize,
        strict: bool,
    ) -> String {
        replace_runs(
            text,
            |b| b.is_ascii_hexdigit() || b == sep,
            |run, before, after| {
                if strict {
                    let groups: Vec<&str> = run.split(char::from(sep)).collect();
                    let fits = groups.len() == count
                        && groups.iter().all(|g| g.len() == width)
                        && word_edge(before)
                        && word_edge(after);
                    // Without a word such as "MAC" before it: a digit in every group (not
                    // `dead.beef.cafe`) and a hex letter somewhere (not `2026.1025.0413`)
                    let looks_hex = groups.iter().all(|g| g.bytes().any(|b| b.is_ascii_digit()))
                        && run.bytes().any(|b| b.is_ascii_alphabetic());
                    if !fits || !(looks_hex || mac_context(text, run)) {
                        return None;
                    }
                    let key: String = groups.concat().to_ascii_lowercase();
                    if key.chars().all(|c| c == '0') || key.chars().all(|c| c == 'f') {
                        return None;
                    }
                    return Some(self.placeholder(Kind::Mac, &mac_key(&key)));
                }
                // The groups and where each starts in the run
                let mut groups: Vec<(usize, &str)> = Vec::new();
                let mut start = 0;
                for (i, b) in run.bytes().enumerate() {
                    if b == sep {
                        groups.push((start, &run[start..i]));
                        start = i + 1;
                    }
                }
                groups.push((start, &run[start..]));
                let fits = |g: &str| g.len() == width;
                let mut i = 0;
                let mut out = String::new();
                let mut last = 0;
                while i < groups.len() {
                    if !fits(groups[i].1) {
                        i += 1;
                        continue;
                    }
                    let first = i;
                    while i < groups.len() && fits(groups[i].1) {
                        i += 1;
                    }
                    if i - first != count {
                        continue;
                    }
                    let from = groups[first].0;
                    let to = groups[i - 1].0 + width;
                    // At the run's edge the word around must end there too
                    if (from == 0 && !word_edge(before)) || (to == run.len() && !word_edge(after)) {
                        continue;
                    }
                    let digits: String = groups[first..i]
                        .iter()
                        .flat_map(|g| g.1.chars())
                        .collect::<String>()
                        .to_ascii_lowercase();
                    if digits.chars().all(|c| c == '0') || digits.chars().all(|c| c == 'f') {
                        continue;
                    }
                    out.push_str(&run[last..from]);
                    out.push_str(&self.placeholder(Kind::Mac, &mac_key(&digits)));
                    last = to;
                }
                (last > 0).then(|| {
                    out.push_str(&run[last..]);
                    out
                })
            },
        )
    }

    /// 12 hex digits standing alone right after a word such as "MAC" (`MAC aabbccddee01`):
    /// elsewhere they could be a commit or a hash.
    fn replace_bare_macs(&mut self, text: &str) -> String {
        replace_runs(
            text,
            |b| b.is_ascii_hexdigit(),
            |run, before, after| {
                if run.len() != 12 || !word_edge(before) || !word_edge(after) {
                    return None;
                }
                if !mac_context(text, run) {
                    return None;
                }
                let key = run.to_ascii_lowercase();
                if key.chars().all(|c| c == '0') || key.chars().all(|c| c == 'f') {
                    return None;
                }
                Some(self.placeholder(Kind::Mac, &mac_key(&key)))
            },
        )
    }

    /// The MAC inside a USB network interface's name: `wlx` or `enx` and 12 hex digits.
    fn replace_interface_macs(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let b = text.as_bytes();
        let mut last = 0;
        let mut i = 0;
        while i + 15 <= b.len() {
            // Bytes first: `i` is a char boundary only where an ASCII prefix starts
            let prefix = &b[i..i + 3];
            let starts = (prefix == b"wlx" || prefix == b"enx")
                && word_edge(text[..i].chars().next_back())
                && b[i + 3..i + 15].iter().all(u8::is_ascii_hexdigit)
                && word_edge(text[i + 15..].chars().next());
            if starts {
                let digits = text[i + 3..i + 15].to_ascii_lowercase();
                out.push_str(&text[last..i + 3]);
                out.push_str(&self.placeholder(Kind::Mac, &mac_key(&digits)));
                last = i + 15;
                i += 15;
            } else {
                i += 1;
            }
        }
        out.push_str(&text[last..]);
        out
    }

    /// Every known name in one pass: case-insensitive, Unicode included ("JÉRÔME DUPRÉ"
    /// for "jérôme dupré"), whole words only; where matches overlap the leftmost, then the
    /// longest wins. The text is lowercased once, keeping where each character came from.
    fn replace_literals(&mut self, text: &str) -> String {
        let Some(matcher) = self.matcher.clone() else {
            return text.to_string();
        };
        // The lowercased text, and for each of its bytes where its character starts in
        // `text` (lowercasing can change a character's length)
        let mut low = String::with_capacity(text.len());
        let mut origin = Vec::with_capacity(text.len() + 1);
        for (i, c) in text.char_indices() {
            for lc in lower_char(c) {
                let mut buf = [0u8; 4];
                let s = lc.encode_utf8(&mut buf);
                origin.extend(std::iter::repeat_n(i, s.len()));
                low.push_str(s);
            }
        }
        origin.push(text.len());
        // A match must start and end where an original character's lowercase does
        let whole = |j: usize| j == 0 || j == low.len() || origin[j] != origin[j - 1];
        // Candidates (start, end, literal) in the original text
        let mut found: Vec<(usize, usize, usize)> = Vec::new();
        for m in matcher.find_overlapping_iter(&low) {
            let (j0, j1) = (m.start(), m.end());
            if !whole(j0) || !whole(j1) {
                continue;
            }
            let (start, end) = (origin[j0], origin[j1]);
            let before = text[..start].chars().next_back();
            let after = text[end..].chars().next();
            let lit = &self.literals[m.pattern().as_usize()];
            if !word_edge(before) || !word_edge(after) {
                continue;
            }
            if lit.variant && (before == Some('.') || after == Some('.')) {
                continue;
            }
            found.push((start, end, m.pattern().as_usize()));
        }
        if found.is_empty() {
            return text.to_string();
        }
        found.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for (start, end, i) in found {
            if start < last {
                continue;
            }
            out.push_str(&text[last..start]);
            let (kind, value) = (self.literals[i].kind, self.literals[i].value.clone());
            let p = self.placeholder(kind, &value);
            out.push_str(&p);
            last = end;
        }
        out.push_str(&text[last..]);
        out
    }

    /// Email addresses, whole (`jane.doe@example.com`, `jörg@exämple.de` become
    /// `<email-1>`). The last part of the domain must be letters, and not a systemd unit
    /// type (`user@1000.service`) or a file extension (`icon@2x.png`).
    fn replace_emails(&mut self, text: &str) -> String {
        const NOT_TLDS: &[&str] = &[
            "service",
            "socket",
            "target",
            "scope",
            "slice",
            "mount",
            "automount",
            "timer",
            "path",
            "device",
            "swap",
            "png",
            "jpg",
            "jpeg",
            "gif",
            "svg",
            "ico",
            "webp",
            "json",
            "conf",
            "so",
            "log",
            "txt",
        ];
        if !text.contains('@') {
            return text.to_string();
        }
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let at = |k: usize| chars.get(k).map_or(text.len(), |c| c.0);
        let local = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
        let domain = |c: char| c.is_alphanumeric() || c == '.' || c == '-';
        let mut out = String::with_capacity(text.len());
        // `last`: the char index replaced up to
        let (mut last, mut k) = (0, 0);
        while k < chars.len() {
            if chars[k].1 != '@' {
                k += 1;
                continue;
            }
            let mut s = k;
            while s > last && local(chars[s - 1].1) {
                s -= 1;
            }
            while s < k && chars[s].1 == '.' {
                s += 1;
            }
            let mut e = k + 1;
            while e < chars.len() && domain(chars[e].1) {
                e += 1;
            }
            while e > k + 1 && matches!(chars[e - 1].1, '.' | '-') {
                e -= 1;
            }
            let dom = &text[at(k + 1)..at(e)];
            let tld = lower(dom.rsplit('.').next().unwrap_or(""));
            let ok = s < k
                && dom.contains('.')
                && !dom.split('.').any(str::is_empty)
                && tld.chars().count() >= 2
                && tld.chars().all(char::is_alphabetic)
                && !NOT_TLDS.contains(&tld.as_str())
                && word_edge(text[..at(s)].chars().next_back())
                && word_edge(text[at(e)..].chars().next());
            if ok {
                out.push_str(&text[at(last)..at(s)]);
                let p = self.placeholder(Kind::Email, &text[at(s)..at(e)]);
                out.push_str(&p);
                last = e;
                k = e;
            } else {
                k += 1;
            }
        }
        out.push_str(&text[at(last)..]);
        out
    }

    /// The account in a home folder, whoever's and however short (`/home/jo/…`,
    /// `/var/home/x`, `/Users/x`, `C:\Users\Jane Smith\…`): its name, whole, becomes a user
    /// placeholder. Only where a path starts (the text's start, after a space, a quote,
    /// `=`, `(` and the like, or after a drive `C:`), never inside a URL or another path
    /// (`/api/users/42`, `https://x/home/index.html`).
    fn replace_home_dirs(&mut self, text: &str) -> String {
        const PREFIXES: &[(&str, bool)] =
            &[("/home/", false), ("/users/", true), ("\\users\\", true)];
        const SHARED: &[&str] = &["public", "default", "default user", "all users", "shared"];
        let stop = |c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '/' | '\\'
                        | '"'
                        | '\''
                        | '<'
                        | '>'
                        | ':'
                        | ';'
                        | ','
                        | '|'
                        | '('
                        | ')'
                        | '`'
                        | '*'
                        | '?'
                        | '['
                        | ']'
                        | '{'
                        | '}'
                        | '='
                )
        };
        let path_start = |c: Option<char>| match c {
            None => true,
            Some(c) => {
                c.is_whitespace()
                    || matches!(
                        c,
                        '"' | '\'' | '=' | '(' | '[' | '{' | ',' | ';' | ':' | '>' | '`'
                    )
            }
        };
        // ASCII lowercasing keeps every byte where it was
        let low = text.to_ascii_lowercase();
        let mut hits: Vec<(usize, usize)> = Vec::new();
        for (p, windows_like) in PREFIXES {
            let mut from = 0;
            while let Some(i) = low[from..].find(p) {
                let at = from + i;
                let mut start = at + p.len();
                from = start;
                // Where the path starts: before `/var` (`/var/home`), a drive (`C:`) and
                // the extra backslashes of an escaped path
                let mut head = at;
                while text[..head].ends_with('\\') {
                    head -= 1;
                }
                if !windows_like && low[..head].ends_with("/var") {
                    head -= 4;
                }
                let b = text.as_bytes();
                if *windows_like
                    && head >= 2
                    && b[head - 1] == b':'
                    && b[head - 2].is_ascii_alphabetic()
                    && (head == 2 || !b[head - 3].is_ascii_alphanumeric())
                {
                    head -= 2;
                }
                if !path_start(text[..head].chars().next_back()) {
                    continue;
                }
                while text[start..].starts_with('\\') {
                    start += 1;
                }
                let rest = &text[start..];
                let mut len = rest.find(stop).unwrap_or(rest.len());
                // Windows and macOS account names can hold spaces: take them when the
                // name runs on to the next separator on the same line
                if *windows_like {
                    if let Some(sep) = rest.find(['/', '\\', '\n', '\r']) {
                        let run = &rest[..sep];
                        let ends_at_sep = matches!(rest.as_bytes()[sep], b'/' | b'\\');
                        if ends_at_sep
                            && !run.contains(['\t'])
                            && !run.chars().any(|c| c != ' ' && stop(c))
                        {
                            len = sep;
                        }
                    }
                }
                let name = &rest[..len];
                if name.trim().is_empty() || SHARED.contains(&lower(name).as_str()) {
                    continue;
                }
                hits.push((start, start + len));
            }
        }
        hits.sort();
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for (s, e) in hits {
            if s < last {
                continue;
            }
            out.push_str(&text[last..s]);
            let p = self.placeholder(Kind::User, &text[s..e]);
            out.push_str(&p);
            last = e;
        }
        out.push_str(&text[last..]);
        out
    }

    fn replace_ipv4(&mut self, text: &str) -> String {
        replace_runs(
            text,
            |b| b.is_ascii_digit() || b == b'.',
            |run, before, after| {
                // A sentence may end right after the address
                let core = run.trim_end_matches('.');
                if run.starts_with('.') || !word_edge(before) || !word_edge(after) {
                    return None;
                }
                let ip: std::net::Ipv4Addr = parse_dotted_quad(core)?;
                let o = ip.octets();
                if ip.is_loopback() || ip.is_unspecified() || o[0] == 255 {
                    return None;
                }
                let lan =
                    ip.is_private() || ip.is_link_local() || (o[0] == 100 && o[1] & 0xc0 == 64);
                let kind = if lan { Kind::LanIp } else { Kind::Ip };
                Some(format!(
                    "{}{}",
                    self.placeholder(kind, core),
                    &run[core.len()..]
                ))
            },
        )
    }

    fn replace_ipv6(&mut self, text: &str) -> String {
        replace_runs(
            text,
            |b| b.is_ascii_hexdigit() || b == b':' || b == b'.',
            |run, before, after| {
                if !word_edge(before) || !word_edge(after) || run.matches(':').count() < 2 {
                    return None;
                }
                let core = run.trim_end_matches('.');
                let (core, ip) = match core.parse::<std::net::Ipv6Addr>() {
                    Ok(ip) => (core, ip),
                    // "fe80::1:" at the end of a phrase
                    Err(_) if core.ends_with(':') && !core.ends_with("::") => {
                        let c = &core[..core.len() - 1];
                        (c, c.parse().ok()?)
                    }
                    Err(_) => return None,
                };
                if ip.is_loopback() || ip.is_unspecified() {
                    return None;
                }
                let seg = ip.segments()[0];
                let lan = seg & 0xffc0 == 0xfe80 || seg & 0xfe00 == 0xfc00;
                let kind = if lan { Kind::LanIp6 } else { Kind::Ip6 };
                Some(format!(
                    "{}{}",
                    self.placeholder(kind, core),
                    &run[core.len()..]
                ))
            },
        )
    }
}

/// Words that say a MAC address follows.
const MAC_WORDS: &[&str] = &[
    "mac",
    "ether",
    "hwaddr",
    "bssid",
    "lladdr",
    "bdaddr",
    "bluetooth",
];

/// Whether a word such as "MAC" comes up to 40 bytes before `run` (a slice of `text`) on
/// the same line.
fn mac_context(text: &str, run: &str) -> bool {
    let start = (run.as_ptr() as usize).saturating_sub(text.as_ptr() as usize);
    let mut from = start.saturating_sub(40);
    while !text.is_char_boundary(from) {
        from -= 1;
    }
    let before = &text[from..start.min(text.len())];
    let line = before
        .rsplit('\n')
        .next()
        .unwrap_or(before)
        .to_ascii_lowercase();
    MAC_WORDS.iter().any(|w| line.contains(w))
}

/// 12 hex digits as `aa:bb:cc:dd:ee:ff`, so every form of one MAC gets one number.
fn mac_key(digits: &str) -> String {
    digits
        .as_bytes()
        .chunks(2)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join(":")
}

/// Not a letter or digit, so a match is a whole word (`_` is an edge: `jane_backup`
/// still names the user).
fn word_edge(c: Option<char>) -> bool {
    !c.is_some_and(char::is_alphanumeric)
}

/// `a.b.c.d` with 1–3 digits each, each at most 255.
fn parse_dotted_quad(s: &str) -> Option<std::net::Ipv4Addr> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut o = [0u8; 4];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 3 {
            return None;
        }
        o[i] = p.parse().ok()?;
    }
    Some(std::net::Ipv4Addr::from(o))
}

/// Calls `f` on each maximal run of ASCII bytes accepted by `in_run`, with the characters
/// before and after it; a `Some` replaces the run.
fn replace_runs(
    text: &str,
    in_run: impl Fn(u8) -> bool,
    mut f: impl FnMut(&str, Option<char>, Option<char>) -> Option<String>,
) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut last) = (0, 0);
    while i < b.len() {
        if !in_run(b[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && in_run(b[i]) {
            i += 1;
        }
        // Runs are ASCII, so these are char boundaries
        let before = text[..start].chars().next_back();
        let after = text[i..].chars().next();
        if let Some(rep) = f(&text[start..i], before, after) {
            out.push_str(&text[last..start]);
            out.push_str(&rep);
            last = i;
        }
    }
    out.push_str(&text[last..]);
    out
}

// ------------------------------------------------------------------ writing

/// A file as it goes into the bundle: scrubbed of `secrets` and of what looks secret,
/// then (with a redactor) of personal details, then cut to its size limit. JSON stays
/// valid JSON ([`transform`]).
pub fn finish_file(f: &BundleFile, secrets: &[String], redactor: Option<&mut Redactor>) -> String {
    let mut text = transform(&f.name, &f.text, &mut |t| scrub_secrets(t, secrets));
    if let Some(r) = redactor {
        text = redact_file(&f.name, &text, r);
    }
    match f.max_bytes {
        Some(max) => tail(&text, max).to_string(),
        None => text,
    }
}

/// The newest part of a log for the window to show, scrubbed as a report's files are.
pub fn recent_log(text: &str, secrets: &[String]) -> String {
    const MAX_BYTES: usize = 256 * 1024;
    // Cut first (at a line start, and a cut private key is still removed), so a big log isn't
    // scrubbed whole; scrubbing only shortens it
    scrub_secrets(tail(text, MAX_BYTES), secrets)
}

/// Write the bundle into a new folder `pyrovision-diagnostics-<UTC time>` under `parent`
/// (created when missing; an existing bundle is never overwritten), each file through
/// [`finish_file`]. Ends with a `README.txt` that lists the files and what was removed.
/// Returns the folder.
pub fn write_bundle(
    parent: &Path,
    files: &[BundleFile],
    mut redactor: Option<&mut Redactor>,
    secrets: &[String],
    now: u64,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(parent)?;
    let stamp = file_stamp(now);
    let dir = (0..100)
        .map(|n| {
            let name = if n == 0 {
                format!("pyrovision-diagnostics-{stamp}")
            } else {
                format!("pyrovision-diagnostics-{stamp}-{n}")
            };
            parent.join(name)
        })
        .find(|d| make_private_dir(d).is_ok())
        .ok_or_else(|| std::io::Error::other("can't create a new bundle folder"))?;
    let mut listing = Vec::new();
    for f in files {
        let text = finish_file(f, secrets, redactor.as_deref_mut());
        let path = dir.join(&f.name);
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&path, &text)?;
        listing.push((f.name.clone(), f.about.clone(), text.len()));
    }
    let readme = readme(&listing, redactor.as_deref(), now);
    std::fs::write(dir.join("README.txt"), readme)?;
    Ok(dir)
}

/// The UTC time for a file name: `20261101-142233`.
pub(crate) fn file_stamp(now: u64) -> String {
    utc_rfc3339(now)
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == 'T')
        .collect::<String>()
        .replace('T', "-")
}

#[cfg(unix)]
pub(crate) fn make_private_dir(d: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(d)
}

#[cfg(not(unix))]
pub(crate) fn make_private_dir(d: &Path) -> std::io::Result<()> {
    std::fs::create_dir(d)
}

/// Personal details that are removed, for the README and the listing.
pub const PERSONAL_KINDS: &str = "user names, the computer's name, device names, IP and MAC \
addresses, Wi-Fi names, serial numbers and email addresses";

pub const NEVER_INCLUDED: &str = "Never in it: the engine's key, the encryption key, \
link or pairing tokens (or their hashes), private keys, an app's arguments, working folder and \
environment values (host-config.json shows each app's program, argument count and variable \
names), window titles, the machine id, and hardware serials other than monitors' (removed \
with the personal details). Values Pyrovision Host knows are secret are removed by value \
everywhere, and app launch errors that older Pyrovision Host versions logged lose their whole \
command line. In the logs, secrets are also removed by their form (`--password x`, \
`--setenv=K=x`, `Authorization: x`, a URL's password, `?token=x`), a best effort for other \
lines older versions wrote with an app's arguments. Removal by form can't find a secret nothing names, so \
read host.log and engine.log before you share them.";

/// README.txt: what made the files, what was removed and kept, and the listing
/// (name, what it holds, size). Also the report's (`report.rs`).
pub(crate) fn readme(
    listing: &[(String, String, usize)],
    redactor: Option<&Redactor>,
    now: u64,
) -> String {
    let mut s = format!(
        "Pyrovision diagnostics, made {} by Pyrovision Host {} ({}).\n\n\
         Pyrovision Host wrote these files on this PC and sent nothing anywhere. Look \
         through them before you share them.\n\n",
        utc_rfc3339(now),
        crate::VERSION,
        crate::COMMIT
    );
    match redactor.filter(|r| !r.groups.is_empty()) {
        Some(r) => {
            let kept: Vec<&str> = RedactGroup::ALL
                .iter()
                .filter(|g| !r.groups.contains(g))
                .map(|g| g.label())
                .collect();
            if kept.is_empty() {
                s.push_str(&format!(
                    "Personal details removed ({PERSONAL_KINDS}), each replaced by a numbered \
                     placeholder such as <user-1> or <lan-ip-2>; make and model are kept.\n"
                ));
            } else {
                let removed: Vec<&str> = r.groups.iter().map(|g| g.label()).collect();
                s.push_str(&format!(
                    "Personal details removed: {}, each replaced by a numbered placeholder \
                     such as <user-1> or <lan-ip-2>; make and model are kept. NOT removed, \
                     as chosen: {}.\n",
                    removed.join(", "),
                    kept.join(", ")
                ));
            }
            let sum = r.summary();
            if sum.is_empty() {
                s.push_str("None of them were found.\n");
            }
            for (group, n) in sum {
                s.push_str(&format!("  {group}: {n} different\n"));
            }
            if r.groups.contains(&RedactGroup::Wifi)
                && !r.literals.iter().any(|l| l.kind == Kind::Wifi)
            {
                s.push_str("  Wi-Fi names: none found to remove (this PC listed none)\n");
            }
        }
        None => s.push_str(&format!(
            "Personal details were NOT removed ({PERSONAL_KINDS}). Run \
             `pyrovision-host --diagnostics <folder> --redact` for a copy without them.\n"
        )),
    }
    s.push_str(&format!("\n{NEVER_INCLUDED}\n"));
    s.push_str("\nFiles:\n");
    for (name, about, size) in listing {
        s.push_str(&format!("  {name} ({size} bytes): {about}\n"));
    }
    s
}

// ------------------------------------------------------------------ command line

#[derive(Debug, Clone, PartialEq)]
pub struct CliArgs {
    pub dir: PathBuf,
    /// `--redact` / `--no-redact`; `None` asks on a terminal and redacts otherwise.
    pub redact: Option<bool>,
}

pub const USAGE: &str = "usage: pyrovision-host --diagnostics <folder> [--redact | --no-redact]";

/// The arguments after `--diagnostics`.
pub fn parse_args(args: &[String]) -> Result<CliArgs, String> {
    let mut dir = None;
    let mut redact = None;
    for a in args {
        match a.as_str() {
            "--redact" | "--no-redact" => {
                let on = a == "--redact";
                if redact.is_some_and(|r| r != on) {
                    return Err("--redact and --no-redact together".into());
                }
                redact = Some(on);
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s if dir.is_none() => dir = Some(PathBuf::from(s)),
            s => return Err(format!("one folder only (got {s} too)")),
        }
    }
    Ok(CliArgs {
        dir: dir.ok_or("the folder to write the bundle into is missing")?,
        redact,
    })
}

/// Collect, show what the bundle holds, decide on redaction (`interactive`: ask on
/// `input`), write it. Prints to `out`; personal details are counted, never printed.
pub async fn run(
    host: &Host,
    args: &CliArgs,
    personal: &Personal,
    interactive: bool,
    out: &mut dyn Write,
    input: &mut dyn BufRead,
) -> Result<PathBuf, String> {
    let _ = writeln!(out, "Collecting Pyrovision diagnostics (nothing is sent)…");
    let files = collect(host).await;
    let secrets = host.bundle_secrets();
    let mut probe = Redactor::new(personal);
    let mut sizes = Vec::with_capacity(files.len());
    for f in &files {
        sizes.push(finish_file(f, &secrets, Some(&mut probe)).len());
    }
    let _ = writeln!(out, "\nThe bundle will hold:");
    for (f, size) in files.iter().zip(&sizes) {
        let _ = writeln!(out, "  {} (about {size} bytes): {}", f.name, f.about);
    }
    let found = probe.summary();
    let _ = writeln!(out, "\nPersonal details found ({PERSONAL_KINDS}):");
    if found.is_empty() {
        let _ = writeln!(out, "  none");
    }
    for (group, n) in &found {
        let _ = writeln!(out, "  {group}: {n} different");
    }
    let redact = match args.redact {
        Some(r) => r,
        None if interactive => {
            let _ = write!(out, "\nRemove them from the bundle? [Y/n] ");
            let _ = out.flush();
            let mut answer = String::new();
            let _ = input.read_line(&mut answer);
            !answer.trim().eq_ignore_ascii_case("n") && !answer.trim().eq_ignore_ascii_case("no")
        }
        None => true,
    };
    let mut redactor = Redactor::new(personal);
    let dir = write_bundle(
        &args.dir,
        &files,
        redact.then_some(&mut redactor),
        &secrets,
        now_unix(),
    )
    .map_err(|e| format!("{}: {e}", args.dir.display()))?;
    let _ = writeln!(
        out,
        "\nWrote {}{}.\nNothing was sent anywhere. README.txt lists every file; look through \
         them before you share them.",
        dir.display(),
        if redact {
            ", personal details removed"
        } else {
            ", personal details NOT removed (--redact removes them)"
        }
    );
    Ok(dir)
}

/// `pyrovision-host --diagnostics …` (`rest`: the arguments after it). Returns the exit
/// code. Never asks on Windows: a GUI program can't read the console reliably.
pub fn cli(host: Host, rest: &[String]) -> i32 {
    use std::io::IsTerminal;
    let args = match parse_args(rest) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("pyrovision-host --diagnostics: {e}\n{USAGE}");
            return 2;
        }
    };
    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("pyrovision-host --diagnostics: {e}");
            return 1;
        }
    };
    let interactive =
        !cfg!(windows) && std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let result = rt.block_on(async {
        let personal = Personal::discover(&host).await;
        let stdin = std::io::stdin();
        run(
            &host,
            &args,
            &personal,
            interactive,
            &mut std::io::stdout(),
            &mut stdin.lock(),
        )
        .await
    });
    match result {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("pyrovision-host --diagnostics: {e}");
            1
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::platform::linux::desktop::Desktop;

    #[test]
    fn the_desktop_version_comes_from_that_desktop_only() {
        assert_eq!(
            desktop_version_command(Desktop::Hyprland).unwrap().0,
            "hyprctl"
        );
        assert_eq!(
            desktop_version_command(Desktop::Gnome).unwrap().0,
            "gnome-shell"
        );
        assert_eq!(
            desktop_version_command(Desktop::Kde).unwrap().0,
            "plasmashell"
        );
        for d in [
            Desktop::Sway,
            Desktop::Gamescope,
            Desktop::X11,
            Desktop::Other,
        ] {
            assert!(desktop_version_command(d).is_none(), "{d:?}");
        }
        let v = |d, out: &str| parse_desktop_version(d, out);
        assert_eq!(
            v(Desktop::Hyprland, r#"{"tag":"v0.52.1","version":"0.52.1"}"#).as_deref(),
            Some("v0.52.1")
        );
        assert_eq!(
            v(Desktop::Hyprland, r#"{"version":"0.52.1"}"#).as_deref(),
            Some("0.52.1")
        );
        assert_eq!(
            v(Desktop::Gnome, "GNOME Shell 48.7\n").as_deref(),
            Some("48.7")
        );
        assert_eq!(
            v(Desktop::Kde, "plasmashell 6.3.6\n").as_deref(),
            Some("6.3.6")
        );
        assert_eq!(v(Desktop::Kde, ""), None);
        assert_eq!(v(Desktop::Gnome, "command not found"), None);
        assert_eq!(v(Desktop::Other, "1.0"), None);
    }
}
