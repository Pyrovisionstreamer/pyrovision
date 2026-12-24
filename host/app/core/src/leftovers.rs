//! Linux, Settings › Remove Pyrovision: what `pacman -R pyrovision` leaves behind, and
//! removing the items in the user's own account that the user picked.
//!
//! Owner rule (2026-11-08): nothing stays on the PC without the user seeing it and choosing.
//! Each item is listed with a toggle; pairings and settings default to keep, everything else
//! to remove. The list is the package scriptlet's (`engine/packaging/arch/pyrovision.install`,
//! `post_remove`); a test keeps the two the same.
//!
//! Safety: the window sends item ids, never paths. Each path is worked out here from `HOME`
//! and the XDG base folders (an XDG value counts only when it is an absolute path, as the
//! spec says), and nothing else is ever deleted. A symbolic link at an item's path is removed
//! itself; what it points at is never touched, and a folder's contents are removed without
//! following links in it (`std::fs::remove_dir_all` doesn't follow them). The root
//! auto-installer's files need administrator rights: they are only checked and listed with
//! the exact commands to run, never run from here.

use crate::error::{Error, Result};
use serde::Serialize;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The XDG base a user item lives under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Base {
    Config,
    State,
    Data,
    /// Where Pyrovision Host before 2026-11-09 put its settings when `XDG_CONFIG_HOME` was a
    /// relative path: against the working directory ([`UserEnv::with_old_config`])...
    OldCwd,
    /// ...or against `HOME`, where the Host usually starts. Each is its own item.
    OldHome,
}

/// What is expected at an item's path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A symbolic link (systemd's start-at-login link); a plain file there goes too.
    Link,
    File,
    Folder,
}

struct UserDef {
    id: &'static str,
    base: Base,
    /// Below the base folder.
    rel: &'static str,
    kind: Kind,
    label: &'static str,
    help: &'static str,
    keep_by_default: bool,
}

/// The user items, in the scriptlet's order.
const USER_ITEMS: [UserDef; 5] = [
    UserDef {
        id: "engine-login",
        base: Base::Config,
        rel: "systemd/user/graphical-session.target.wants/pyrovision-engine.service",
        kind: Kind::Link,
        label: "Pyrovision service at login",
        help: "The link that starts the Pyrovision service when you log in.",
        keep_by_default: false,
    },
    UserDef {
        id: "autostart",
        base: Base::Config,
        rel: "autostart/pyrovision-host.desktop",
        kind: Kind::File,
        label: "Start at login entry",
        help: "Starts Pyrovision Host when you log in.",
        keep_by_default: false,
    },
    UserDef {
        id: "state",
        base: Base::State,
        rel: "pyrovision",
        kind: Kind::Folder,
        label: "Reports and stream records",
        help: "Saved reports, the stream history and crash records.",
        keep_by_default: false,
    },
    UserDef {
        id: "web-data",
        base: Base::Data,
        rel: "app.pyrovision.host",
        kind: Kind::Folder,
        label: "Window data",
        help: "What the Pyrovision Host window keeps between starts.",
        keep_by_default: false,
    },
    UserDef {
        id: "config",
        base: Base::Config,
        rel: "pyrovision",
        kind: Kind::Folder,
        label: "Pairings and settings",
        help:
            "Keep them to reinstall without pairing again. Removed, every device has to pair again.",
        keep_by_default: true,
    },
];

/// The items at the older locations, each candidate its own item. Listed only when what is
/// there is the Host's own ([`is_ours`]): a relative `XDG_CONFIG_HOME` like `.` resolved
/// against a working directory can name anyone's folder.
const OLD_ITEMS: [UserDef; 4] = [
    old_autostart("old-autostart-cwd", Base::OldCwd),
    old_config("old-config-cwd", Base::OldCwd),
    old_autostart("old-autostart-home", Base::OldHome),
    old_config("old-config-home", Base::OldHome),
];

const fn old_autostart(id: &'static str, base: Base) -> UserDef {
    UserDef {
        id,
        base,
        rel: "autostart/pyrovision-host.desktop",
        kind: Kind::File,
        label: "Start at login entry (older location)",
        help: "An earlier version put it here because XDG_CONFIG_HOME is a relative path.",
        keep_by_default: false,
    }
}

const fn old_config(id: &'static str, base: Base) -> UserDef {
    UserDef {
        id,
        base,
        rel: "pyrovision",
        kind: Kind::Folder,
        label: "Pairings and settings (older location)",
        help: "An earlier version kept them here because XDG_CONFIG_HOME is a relative path.",
        keep_by_default: true,
    }
}

/// Whether what is at an older-location path is the Host's own: a settings folder with
/// `host.json` in it and nothing that marks another project's folder; a login entry that is
/// a plain file starting Pyrovision.
fn is_ours(path: &Path, kind: Kind) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    match kind {
        Kind::Folder => {
            const FOREIGN: [&str; 6] = [".git", ".hg", ".svn", "Cargo.toml", "package.json", "src"];
            meta.is_dir()
                && std::fs::symlink_metadata(path.join(crate::store::CONFIG_FILE))
                    .is_ok_and(|m| m.is_file())
                && FOREIGN
                    .iter()
                    .all(|f| std::fs::symlink_metadata(path.join(f)).is_err())
        }
        Kind::File | Kind::Link => {
            if !meta.is_file() || meta.len() > 64 * 1024 {
                return false;
            }
            let Ok(text) = std::fs::read_to_string(path) else {
                return false;
            };
            let line = |k: &str| {
                text.lines()
                    .find_map(|l| l.trim().strip_prefix(k).map(str::to_string))
            };
            text.lines().any(|l| l.trim() == "[Desktop Entry]")
                && line("Name=").is_some_and(|n| n.starts_with("Pyrovision"))
                && line("Exec=").is_some_and(|e| e.to_lowercase().contains("pyrovision"))
        }
    }
}

fn all_defs() -> impl Iterator<Item = &'static UserDef> {
    USER_ITEMS.iter().chain(OLD_ITEMS.iter())
}

/// The ids [`remove`] takes.
pub fn user_ids() -> impl Iterator<Item = &'static str> {
    USER_ITEMS.iter().map(|d| d.id)
}

/// HOME and the XDG base folders the user items live under. `None`: not known (no `HOME`,
/// or one that isn't a usable absolute folder), so that item can't be listed or removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserEnv {
    config: Option<PathBuf>,
    state: Option<PathBuf>,
    data: Option<PathBuf>,
    home: Option<PathBuf>,
    /// A relative `XDG_CONFIG_HOME`, resolved as earlier versions did: against the working
    /// directory ([`Base::OldCwd`]) and against `HOME` ([`Base::OldHome`]).
    old_cwd: Option<PathBuf>,
    old_home: Option<PathBuf>,
}

/// An absolute path that isn't `/` itself.
fn usable(p: PathBuf) -> Option<PathBuf> {
    (p.is_absolute() && p.parent().is_some()).then_some(p)
}

impl UserEnv {
    /// From these values of `HOME`, `XDG_CONFIG_HOME`, `XDG_STATE_HOME` and `XDG_DATA_HOME`.
    /// An empty or relative XDG value counts as unset (the XDG spec; the scriptlet's
    /// `${XDG_…:-…}` treats an empty one the same).
    pub fn from_vars(
        home: Option<OsString>,
        xdg_config_home: Option<OsString>,
        xdg_state_home: Option<OsString>,
        xdg_data_home: Option<OsString>,
    ) -> Self {
        let home = home.map(PathBuf::from).and_then(usable);
        let base = |xdg: Option<OsString>, default: &str| {
            crate::store::xdg_dir(xdg)
                .or_else(|| home.as_ref().map(|h| h.join(default)))
                .and_then(usable)
        };
        UserEnv {
            config: base(xdg_config_home, ".config"),
            state: base(xdg_state_home, ".local/state"),
            data: base(xdg_data_home, ".local/share"),
            old_cwd: None,
            old_home: None,
            home,
        }
    }

    /// With the older location of a relative `XDG_CONFIG_HOME` value, resolved against `cwd`
    /// and `HOME` ([`Base::OldConfig`]). An absolute or empty value has none.
    pub fn with_old_config(
        mut self,
        xdg_config_home: Option<OsString>,
        cwd: Option<PathBuf>,
    ) -> Self {
        let Some(rel) = xdg_config_home
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty() && p.is_relative())
        else {
            return self;
        };
        let config = self.config.clone();
        let candidate = |dir: Option<PathBuf>| {
            dir.map(|d| d.join(&rel))
                .and_then(usable)
                .filter(|p| Some(p) != config.as_ref())
        };
        self.old_cwd = candidate(cwd);
        self.old_home = candidate(self.home.clone()).filter(|p| Some(p) != self.old_cwd.as_ref());
        self
    }

    /// This process's environment (and working directory, for the older location).
    pub fn current() -> Self {
        Self::from_vars(
            std::env::var_os("HOME"),
            std::env::var_os("XDG_CONFIG_HOME"),
            std::env::var_os("XDG_STATE_HOME"),
            std::env::var_os("XDG_DATA_HOME"),
        )
        .with_old_config(
            std::env::var_os("XDG_CONFIG_HOME"),
            std::env::current_dir().ok(),
        )
    }

    fn path_of(&self, d: &UserDef) -> Option<PathBuf> {
        let base = match d.base {
            Base::Config => self.config.as_deref(),
            Base::State => self.state.as_deref(),
            Base::Data => self.data.as_deref(),
            Base::OldCwd => self.old_cwd.as_deref(),
            Base::OldHome => self.old_home.as_deref(),
        };
        base.map(|b| b.join(d.rel))
    }
}

/// What is at a path, without following a link there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Found {
    Nothing,
    /// What the item expects (a link at a folder's path counts: it is removed itself).
    Present,
    /// Something else: a folder where a file or a link should be. Left alone.
    Other,
}

fn found_at(path: &Path, kind: Kind) -> Found {
    match std::fs::symlink_metadata(path) {
        Err(_) => Found::Nothing,
        Ok(m) if m.file_type().is_dir() && kind != Kind::Folder => Found::Other,
        Ok(_) => Found::Present,
    }
}

/// One item in the user's account, as the window lists it.
#[derive(Debug, Clone, Serialize)]
pub struct UserItem {
    pub id: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: Kind,
    /// `None`: `HOME` isn't known, so the path isn't either.
    pub path: Option<String>,
    pub found: Found,
    /// The command that removes it by hand (`rm -f` or `rm -rf`, the path quoted): shown
    /// after Remove for anything that comes back once the app has quit. `None` without a
    /// path, or for a path that isn't valid UTF-8 (the window says to remove it by hand).
    pub command: Option<String>,
    /// The toggle's first position (pairings and settings: keep; the rest: remove).
    pub remove_by_default: bool,
}

/// A path as one shell word: single-quoted, a `'` inside written as `'\''`.
fn shell_quote(p: &str) -> String {
    format!("'{}'", p.replace('\'', "'\\''"))
}

/// The command that removes an item of `kind` at `path` by hand ([`UserItem::command`]).
/// `None` for a path that isn't valid UTF-8: shown, it would name another file.
fn rm_command(path: &Path, kind: Kind) -> Option<String> {
    let flags = if kind == Kind::Folder { "-rf" } else { "-f" };
    Some(format!("rm {flags} -- {}", shell_quote(path.to_str()?)))
}

/// One listed item's exact path, as the window was shown it. Removal goes by these only
/// (both passes), never by working the path out again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub id: &'static str,
    /// `None`: `HOME` isn't known.
    pub path: Option<PathBuf>,
    kind: Kind,
    /// An older-location item: removed only while it still passes [`is_ours`].
    old: bool,
}

/// The user items with what is at their paths now, and the exact path behind each.
pub fn scan_user(env: &UserEnv) -> (Vec<UserItem>, Vec<Target>) {
    all_defs()
        .filter_map(|d| {
            let path = env.path_of(d);
            let old = matches!(d.base, Base::OldCwd | Base::OldHome);
            // An older-location item only when the Host's own is there
            if old && !path.as_deref().is_some_and(|p| is_ours(p, d.kind)) {
                return None;
            }
            let item = UserItem {
                id: d.id,
                label: d.label,
                help: d.help,
                kind: d.kind,
                found: path
                    .as_deref()
                    .map_or(Found::Nothing, |p| found_at(p, d.kind)),
                command: path.as_deref().and_then(|p| rm_command(p, d.kind)),
                path: path.as_ref().map(|p| p.display().to_string()),
                remove_by_default: !d.keep_by_default,
            };
            let target = Target {
                id: d.id,
                path,
                kind: d.kind,
                old,
            };
            Some((item, target))
        })
        .unzip()
}

/// The user items with what is at their paths now ([`scan_user`]).
pub fn user_items(env: &UserEnv) -> Vec<UserItem> {
    scan_user(env).0
}

/// The exact paths behind the listed items ([`scan_user`]).
pub fn targets(env: &UserEnv) -> Vec<Target> {
    scan_user(env).1
}

struct RootDef {
    id: &'static str,
    label: &'static str,
    help: &'static str,
    paths: &'static [&'static str],
    commands: &'static [&'static str],
}

/// The root auto-installer (`setup-installer.sh`), as the scriptlet removes it.
const ROOT_ITEMS: [RootDef; 3] = [
    RootDef {
        id: "installer-service",
        label: "Auto-installer service",
        help: "While it stays, it installs as root any Pyrovision package put in its inbox.",
        paths: &[
            "/etc/systemd/system/pyrovision-engine-install.path",
            "/etc/systemd/system/pyrovision-engine-install.service",
        ],
        commands: &[
            "sudo systemctl disable --now pyrovision-engine-install.path",
            "sudo rm -f /etc/systemd/system/pyrovision-engine-install.path",
            "sudo rm -f /etc/systemd/system/pyrovision-engine-install.service",
            "sudo systemctl daemon-reload",
        ],
    },
    RootDef {
        id: "installer-checker",
        label: "Auto-installer checker",
        help: "The program that checks a package before it installs.",
        paths: &["/usr/local/lib/pyrovision-installer"],
        commands: &["sudo rm -rf /usr/local/lib/pyrovision-installer"],
    },
    RootDef {
        id: "installer-inbox",
        label: "Auto-installer inbox",
        help: "Its inbox, work folder and last result.",
        paths: &["/var/lib/pyrovision-installer"],
        commands: &["sudo rm -rf /var/lib/pyrovision-installer"],
    },
];

/// One item that needs administrator rights: listed with the commands that remove it.
#[derive(Debug, Clone, Serialize)]
pub struct RootItem {
    pub id: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub paths: Vec<&'static str>,
    pub found: bool,
    pub commands: Vec<&'static str>,
}

/// The root items, checked under `root` (`/`; a test passes a folder of its own).
pub fn root_items(root: &Path) -> Vec<RootItem> {
    ROOT_ITEMS
        .iter()
        .map(|d| RootItem {
            id: d.id,
            label: d.label,
            help: d.help,
            paths: d.paths.to_vec(),
            found: d
                .paths
                .iter()
                .any(|p| std::fs::symlink_metadata(root.join(p.trim_start_matches('/'))).is_ok()),
            commands: d.commands.to_vec(),
        })
        .collect()
}

/// The command that removes the app itself, run last.
pub const REMOVE_APP: &str = "sudo pacman -R pyrovision";

/// Everything Settings › Remove Pyrovision lists.
#[derive(Debug, Clone, Serialize)]
pub struct Leftovers {
    pub user: Vec<UserItem>,
    /// The exact path behind each listed user item, for the removal (not sent to the window).
    #[serde(skip)]
    pub targets: Vec<Target>,
    pub root: Vec<RootItem>,
    pub remove_app: &'static str,
    /// The desktop settings Pyrovision Host turned off (GNOME/KDE automatic lock and sleep,
    /// `platform::linux::session_ready`): Remove puts them back first, as their Undo does,
    /// since that Undo goes with the app. Filled by [`crate::Host::scan_leftovers`].
    pub session: Vec<SessionSetting>,
}

/// One setting Remove puts back ([`Leftovers::session`]); its result comes back as a
/// [`Removed`] with this id and no path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionSetting {
    pub id: &'static str,
    pub label: &'static str,
}

pub fn scan(env: &UserEnv, root: &Path) -> Leftovers {
    let (user, targets) = scan_user(env);
    Leftovers {
        user,
        targets,
        root: root_items(root),
        remove_app: REMOVE_APP,
        session: vec![],
    }
}

/// One item's removal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Removed {
    pub id: String,
    pub path: Option<String>,
    /// Gone now (removed, or nothing was there).
    pub ok: bool,
    /// Why it stayed (the OS's words), when it did.
    pub reason: Option<String>,
    /// An older-location item that no longer looks like the Host's own ([`CHANGED`]): left
    /// alone, and never offered as a command to run.
    pub changed: bool,
    /// The command that removes it by hand, for anything that comes back after Quit
    /// ([`UserItem::command`]). `None` when it changed, or for a path that isn't valid UTF-8.
    pub command: Option<String>,
}

/// What Remove Pyrovision did ([`crate::Host::remove_leftovers`]).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Outcome {
    /// The engine was confirmed stopped; each chosen item's result.
    Removed { items: Vec<Removed> },
    /// The engine wasn't confirmed stopped: nothing was removed. What to do.
    NotStopped { reason: String },
}

/// Refuse anything but known, distinct user item ids, before anything is touched.
pub fn check_ids(ids: &[String]) -> Result<()> {
    if ids.is_empty() {
        return Err(Error::bad_request("Nothing chosen to remove."));
    }
    for (i, id) in ids.iter().enumerate() {
        if !all_defs().any(|d| d.id == id) || ids[..i].contains(id) {
            return Err(
                Error::bad_request("Pyrovision Host doesn't know that item.")
                    .with_detail(format_args!("leftover id {id:?}")),
            );
        }
    }
    Ok(())
}

/// Remove what is at `path` for an item of `kind`, never following a link: a link there is
/// removed itself; a folder where a file or a link is expected is left alone. Nothing there
/// is fine.
fn remove_path(path: &Path, kind: Kind) -> std::io::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
        Ok(m) => m,
    };
    let ft = meta.file_type();
    if ft.is_symlink() || !ft.is_dir() {
        return std::fs::remove_file(path);
    }
    match kind {
        Kind::Folder => std::fs::remove_dir_all(path),
        Kind::Link | Kind::File => Err(std::io::Error::other("a folder is there, so it was left")),
    }
}

/// Why an older-location item stayed: it no longer looks like the Host's own.
pub const CHANGED: &str = "Not removed: it changed since the list was shown.";

/// [`check_ids`], and every id is one `listed` has.
pub fn check_listed(listed: &[Target], ids: &[String]) -> Result<()> {
    check_ids(ids)?;
    if let Some(id) = ids.iter().find(|i| !listed.iter().any(|t| t.id == *i)) {
        return Err(
            Error::bad_request("The list changed. Open Remove Pyrovision again.")
                .with_detail(format_args!("leftover id {id:?} wasn't listed")),
        );
    }
    Ok(())
}

/// Remove the user items `ids` at the exact paths `listed` recorded ([`scan_user`]; checked
/// with [`check_ids`] first). An id the list didn't have is refused before anything is
/// touched. Each is tried even when another fails; the result says which stayed and why.
pub fn remove(listed: &[Target], ids: &[String]) -> Result<Vec<Removed>> {
    check_listed(listed, ids)?;
    Ok(listed
        .iter()
        .filter(|t| ids.iter().any(|i| i == t.id))
        .map(|t| {
            let r = match &t.path {
                None => Err("HOME isn't set".to_string()),
                // Checked again now: something else may be there since the list was shown
                Some(p) if t.old && std::fs::symlink_metadata(p).is_ok() && !is_ours(p, t.kind) => {
                    Err(CHANGED.to_string())
                }
                Some(p) => remove_path(p, t.kind).map_err(|e| e.to_string()),
            };
            if let (Err(why), Some(p)) = (&r, &t.path) {
                crate::hlog!("pyrovision: can't remove {}: {why}", p.display());
            }
            let changed = matches!(&r, Err(why) if why == CHANGED);
            Removed {
                id: t.id.to_string(),
                path: t.path.as_ref().map(|p| p.display().to_string()),
                ok: r.is_ok(),
                reason: r.err(),
                changed,
                command: t
                    .path
                    .as_deref()
                    .filter(|_| !changed)
                    .and_then(|p| rm_command(p, t.kind)),
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(home: &str) -> UserEnv {
        UserEnv::from_vars(Some(home.into()), None, None, None)
    }

    // Unix-shaped fixtures ("/home/jo"): not absolute paths on Windows.
    #[cfg(unix)]
    #[test]
    fn paths_follow_home_and_absolute_xdg_values_only() {
        let e = env("/home/jo");
        let paths: Vec<_> = user_items(&e)
            .into_iter()
            .map(|i| i.path.unwrap())
            .collect();
        assert_eq!(
            paths,
            [
                "/home/jo/.config/systemd/user/graphical-session.target.wants/pyrovision-engine.service",
                "/home/jo/.config/autostart/pyrovision-host.desktop",
                "/home/jo/.local/state/pyrovision",
                "/home/jo/.local/share/app.pyrovision.host",
                "/home/jo/.config/pyrovision",
            ]
        );
        let e = UserEnv::from_vars(
            Some("/home/jo".into()),
            Some("/x/conf".into()),
            Some("relative/state".into()),
            Some("".into()),
        );
        let paths: Vec<_> = user_items(&e)
            .into_iter()
            .map(|i| i.path.unwrap())
            .collect();
        assert_eq!(
            paths[0],
            "/x/conf/systemd/user/graphical-session.target.wants/pyrovision-engine.service"
        );
        assert_eq!(paths[2], "/home/jo/.local/state/pyrovision");
        assert_eq!(paths[3], "/home/jo/.local/share/app.pyrovision.host");
        assert_eq!(paths[4], "/x/conf/pyrovision");
    }

    // Unix-shaped fixtures ("/home/jo"): not absolute paths on Windows.
    #[cfg(unix)]
    #[test]
    fn no_usable_home_means_no_paths_unless_xdg_gives_one() {
        for home in [None, Some(""), Some("/"), Some("relative/home")] {
            let e = UserEnv::from_vars(home.map(OsString::from), None, None, None);
            assert!(user_items(&e).iter().all(|i| i.path.is_none()), "{home:?}");
        }
        let e = UserEnv::from_vars(None, Some("/x/conf".into()), Some("/".into()), None);
        let items = user_items(&e);
        assert_eq!(items[4].path.as_deref(), Some("/x/conf/pyrovision"));
        // "/" itself is never a base
        assert_eq!(items[2].path, None);
    }

    #[test]
    fn settings_default_to_keep_and_the_rest_to_remove() {
        for i in user_items(&env("/home/jo")) {
            assert_eq!(i.remove_by_default, i.id != "config", "{}", i.id);
        }
    }

    // Unix-shaped fixtures ("/home/jo"): not absolute paths on Windows.
    #[cfg(unix)]
    #[test]
    fn hand_commands_quote_the_path() {
        assert_eq!(
            rm_command(Path::new("/home/jo/.local/state/pyrovision"), Kind::Folder).unwrap(),
            "rm -rf -- '/home/jo/.local/state/pyrovision'"
        );
        assert_eq!(
            rm_command(Path::new("/home/j o'k/a $b"), Kind::Link).unwrap(),
            "rm -f -- '/home/j o'\\''k/a $b'"
        );
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let odd = Path::new(std::ffi::OsStr::from_bytes(b"/home/jo/\xff"));
            assert_eq!(rm_command(odd, Kind::File), None);
        }
        let items = user_items(&env("/home/jo"));
        assert!(items.iter().all(|i| i.command.is_some()));
        let none = UserEnv::from_vars(None, None, None, None);
        assert!(user_items(&none).iter().all(|i| i.command.is_none()));
    }

    #[test]
    fn only_known_distinct_ids_pass() {
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(check_ids(&ids(&["state", "config"])).is_ok());
        assert!(check_ids(&ids(&[])).is_err());
        assert!(check_ids(&ids(&["state", "state"])).is_err());
        assert!(check_ids(&ids(&["../../etc"])).is_err());
        assert!(check_ids(&ids(&["/home/jo/.config/pyrovision"])).is_err());
        assert!(check_ids(&ids(&["state", "keys"])).is_err());
    }
}
