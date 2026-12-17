//! Apps the user defines in the Host ("Add an app"): parsing and
//! validating them, finding the window an app opened, and the environment it starts with.
//! Pure logic; the Host drives it (host.rs) and the platform layer starts the process.

use crate::error::{Error, Result};
use crate::model::{AppEntry, Window, WindowRule};
use std::collections::{BTreeMap, HashSet};

/// A window smaller than this is a splash or a tooltip, not the app.
pub const MIN_WINDOW_W: u32 = 320;
pub const MIN_WINDOW_H: u32 = 200;
pub const MIN_TIMEOUT_S: u32 = 5;
pub const MAX_TIMEOUT_S: u32 = 300;
pub const MAX_ICON_BYTES: usize = 1_048_576;

/// Split a command line into words the way a shell would: whitespace separates, single
/// quotes are literal, double quotes allow `\"` `\\` `\$` `` \` ``, a backslash outside
/// quotes escapes the next character. Nothing is expanded and nothing is run through a
/// shell. On Windows a backslash outside quotes is literal, so `C:\Steam\steam.exe` works.
pub fn split_command(s: &str) -> std::result::Result<Vec<String>, String> {
    split_command_with(s, !cfg!(windows))
}

pub fn split_command_with(
    s: &str,
    posix_escapes: bool,
) -> std::result::Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => cur.push(c),
                        None => return Err("a ' quote is not closed".into()),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') if posix_escapes => match chars.next() {
                            Some(c @ ('"' | '\\' | '$' | '`')) => cur.push(c),
                            Some(c) => {
                                cur.push('\\');
                                cur.push(c);
                            }
                            None => return Err("a \" quote is not closed".into()),
                        },
                        Some(c) => cur.push(c),
                        None => return Err("a \" quote is not closed".into()),
                    }
                }
            }
            '\\' if posix_escapes => {
                in_word = true;
                match chars.next() {
                    Some(c) => cur.push(c),
                    None => return Err("the command ends with a backslash".into()),
                }
            }
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        out.push(cur);
    }
    Ok(out)
}

/// Case-insensitive glob over the whole text: `*` is any run of characters, `?` one.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let t: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn blank(o: &Option<String>) -> bool {
    o.as_deref().map(str::trim).unwrap_or("").is_empty()
}

pub fn rule_is_empty(r: &WindowRule) -> bool {
    blank(&r.class) && blank(&r.title)
}

/// Every pattern the rule has must match; a rule with none matches nothing.
pub fn rule_matches(r: &WindowRule, w: &Window) -> bool {
    if rule_is_empty(r) {
        return false;
    }
    let ok = |pat: &Option<String>, text: &str| {
        blank(pat) || glob_match(pat.as_deref().unwrap_or("").trim(), text)
    };
    ok(&r.class, &w.app) && ok(&r.title, &w.title)
}

/// The program's name from its path: `/usr/bin/steam` and `C:\x\Steam.exe` give `steam`.
pub fn program_name(argv0: &str) -> String {
    let base = argv0.rsplit(['/', '\\']).next().unwrap_or(argv0);
    let lower = base.to_lowercase();
    if lower.ends_with(".exe") {
        base[..base.len() - 4].to_string()
    } else {
        base.to_string()
    }
}

fn area(w: &Window) -> u64 {
    u64::from(w.width) * u64::from(w.height)
}

/// The window of `app`, if any. The biggest candidate wins (the main window, not a small
/// helper). In order:
/// 1. the app's own `window` rule (when it has one, nothing else is tried);
/// 2. a window whose class is the program's name (`steam` for `steam -gamepadui`);
/// 3. only while launching (`known` holds the windows that existed before the launch):
///    the first window that is new, big enough to be the app.
///
/// With `known == None` (is it already running?) only 1 and 2 apply, and any window counts.
pub fn find_window<'a>(
    app: &AppEntry,
    windows: &'a [Window],
    known: Option<&HashSet<String>>,
) -> Option<&'a Window> {
    let fresh = |w: &&Window| known.is_none_or(|k| !k.contains(&w.id));
    let biggest = |it: Vec<&'a Window>| it.into_iter().max_by_key(|w| area(w));
    if !rule_is_empty(&app.window) {
        return biggest(
            windows
                .iter()
                .filter(fresh)
                .filter(|w| rule_matches(&app.window, w))
                .collect(),
        );
    }
    let program = split_command(&app.command)
        .ok()
        .and_then(|v| v.into_iter().next())
        .map(|a| program_name(&a))
        .unwrap_or_default();
    if !program.is_empty() {
        let hit = biggest(
            windows
                .iter()
                .filter(fresh)
                .filter(|w| w.app.eq_ignore_ascii_case(&program))
                .collect(),
        );
        if hit.is_some() {
            return hit;
        }
    }
    known?;
    windows
        .iter()
        .filter(fresh)
        .find(|w| w.width >= MIN_WINDOW_W && w.height >= MIN_WINDOW_H)
}

const APPIMAGE_VARS: [&str; 4] = ["APPDIR", "APPIMAGE", "ARGV0", "OWD"];
/// Set by the Host itself (main.rs) for its own web view.
const HOST_VARS: [&str; 1] = ["WEBKIT_DISABLE_DMABUF_RENDERER"];

/// `v` without the entries that point into `dir` (a colon-separated list or one path);
/// `None` when nothing is left.
fn strip_dir_entries(v: &str, dir: &str) -> Option<String> {
    let inside = |e: &str| e == dir || e.strip_prefix(dir).is_some_and(|r| r.starts_with('/'));
    if !v.split(':').any(inside) {
        return Some(v.to_string());
    }
    let kept: Vec<&str> = v.split(':').filter(|e| !inside(e)).collect();
    if kept.is_empty() {
        None
    } else {
        Some(kept.join(":"))
    }
}

/// The environment an app starts with when the Host starts it itself (not through the
/// user's session manager): the Host's own, minus what the AppImage runtime added
/// (`APPDIR`, `APPIMAGE`, `ARGV0`, `OWD`, and every entry or value that points into the
/// mounted image: `LD_LIBRARY_PATH`, `XDG_DATA_DIRS`, `GTK_PATH`, ...) and minus the Host's
/// own `WEBKIT_DISABLE_DMABUF_RENDERER`; then the app's own variables on top.
pub fn clean_env(
    vars: impl IntoIterator<Item = (String, String)>,
    extra: &BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let vars: Vec<(String, String)> = vars.into_iter().collect();
    let appdir = vars
        .iter()
        .find(|(k, _)| k == "APPDIR")
        .map(|(_, v)| v.trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty());
    let mut out = Vec::new();
    for (k, v) in vars {
        if APPIMAGE_VARS.contains(&k.as_str()) || HOST_VARS.contains(&k.as_str()) {
            continue;
        }
        let v = match &appdir {
            Some(dir) => match strip_dir_entries(&v, dir) {
                Some(v) => v,
                None => continue,
            },
            None => v,
        };
        out.push((k, v));
    }
    for (k, v) in extra {
        out.retain(|(ek, _)| ek != k);
        out.push((k.clone(), v.clone()));
    }
    out
}

/// The program as an absolute path, found in `path` (a colon-separated list; empty entries
/// are skipped, never the current directory). A name with a `/` is left as it is.
///
/// `systemd-run` looks a relative command up in the *caller's* PATH, which under the AppImage
/// starts with the mounted image's `usr/bin`: a same-named binary bundled there would win and
/// disappear on the next update. So the Host resolves it itself, against the cleaned PATH.
#[cfg(unix)]
pub fn resolve_program(program: &str, path: &str) -> Option<String> {
    use std::os::unix::fs::PermissionsExt;
    if program.contains('/') {
        return Some(program.to_string());
    }
    path.split(':').filter(|d| !d.is_empty()).find_map(|dir| {
        let candidate = std::path::Path::new(dir).join(program);
        let meta = std::fs::metadata(&candidate).ok()?;
        (meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .then(|| candidate.to_string_lossy().into_owned())
    })
}

/// Windows: whether a program named without a folder would be found in one of `dirs` (the
/// child's PATH, the Host's own folder, the system folders, then the Host's PATH, as `Command`
/// searches), as it is or with `.exe` or `.com` added; `exists` sees App Execution Aliases
/// too. A name with a folder in it is left to the OS.
/// Lenient on purpose: a miss here stops a launch, so it only says no when nothing fits.
/// Not `cfg(windows)`, so the tests run everywhere.
pub fn found_on_windows(
    program: &str,
    dirs: &[std::path::PathBuf],
    exists: impl Fn(&std::path::Path) -> bool,
) -> bool {
    if program.contains(['\\', '/', ':']) {
        return true;
    }
    dirs.iter().any(|d| {
        ["", ".exe", ".com"]
            .iter()
            .any(|ext| exists(&d.join(format!("{program}{ext}"))))
    })
}

/// For [`found_on_windows`]: something that isn't a folder is there. Not `is_file()`: an App
/// Execution Alias (`%LOCALAPPDATA%\Microsoft\WindowsApps`: wt, winget, the Store's python)
/// is a reparse point that `metadata` can't follow, yet it starts.
pub fn exists_for_launch(p: &std::path::Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_dir())
}

pub fn valid_id(id: &str) -> bool {
    id.strip_prefix("app:").is_some_and(|h| {
        h.len() == 8
            && h.chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    })
}

pub fn new_id() -> String {
    format!("app:{:08x}", rand::random::<u32>())
}

/// A name for a systemd unit or a file: letters and digits only.
pub fn slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        "app".into()
    } else {
        s.chars().take(24).collect()
    }
}

fn valid_env_name(k: &str) -> bool {
    let mut c = k.chars();
    c.next()
        .is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
        && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// What the Host will accept for an app (the desktop UI shows the message as is).
pub fn validate(app: &AppEntry) -> Result<()> {
    let name = app.name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(Error::bad_request("The name must be 1 to 60 characters"));
    }
    match split_command(&app.command) {
        Err(e) => {
            return Err(Error::bad_request(
                "A quote in the command isn't closed. Close it, then save.",
            )
            .with_detail(e))
        }
        Ok(v) if v.is_empty() => return Err(Error::bad_request("The command is empty")),
        Ok(_) => {}
    }
    if app.command.contains('\0') {
        return Err(Error::bad_request(
            "The command has a character Pyrovision Host can't use. Remove it, then save.",
        ));
    }
    if !(MIN_TIMEOUT_S..=MAX_TIMEOUT_S).contains(&app.start_timeout_s) {
        return Err(Error::bad_request(format!(
            "The start timeout must be {MIN_TIMEOUT_S} to {MAX_TIMEOUT_S} seconds"
        )));
    }
    for (k, v) in &app.env {
        if !valid_env_name(k) || v.contains('\0') {
            return Err(Error::bad_request(format!("Not a valid variable: {k}")));
        }
    }
    if app.working_dir.as_deref().is_some_and(|d| d.contains('\0')) {
        return Err(Error::bad_request("The working directory is not valid"));
    }
    for pat in [&app.window.class, &app.window.title].into_iter().flatten() {
        if pat.chars().count() > 200 {
            return Err(Error::bad_request("A window pattern is too long"));
        }
    }
    Ok(())
}

/// Is this a PNG or a JPEG? (The magic bytes; the icon is served as is.)
pub fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(id: &str, app: &str, title: &str, w: u32, h: u32) -> Window {
        Window {
            id: id.into(),
            app: app.into(),
            title: title.into(),
            width: w,
            height: h,
            ..Default::default()
        }
    }

    fn app(command: &str) -> AppEntry {
        AppEntry::new("Test", command)
    }

    #[test]
    fn commands_split_like_a_shell_without_running_one() {
        let s = |c: &str| split_command_with(c, true).unwrap();
        assert_eq!(s("steam -gamepadui"), ["steam", "-gamepadui"]);
        assert_eq!(s("  a   b "), ["a", "b"]);
        assert_eq!(
            s(r#"sh -c 'echo "hi there"; sleep 1'"#),
            ["sh", "-c", r#"echo "hi there"; sleep 1"#]
        );
        assert_eq!(s(r#"x "a b" c\ d"#), ["x", "a b", "c d"]);
        assert_eq!(s(r#""say \"hi\" \$HOME""#), [r#"say "hi" $HOME"#]);
        assert_eq!(s("a '' b"), ["a", "", "b"]);
        // nothing is expanded
        assert_eq!(
            s("echo $HOME ~ *.txt | cat"),
            ["echo", "$HOME", "~", "*.txt", "|", "cat"]
        );
        assert!(s("").is_empty());
        assert!(split_command_with("a 'b", true).is_err());
        assert!(split_command_with("a \"b", true).is_err());
        assert!(split_command_with("a b\\", true).is_err());
        // Windows paths keep their backslashes
        assert_eq!(
            split_command_with(r"C:\Program\steam.exe -x", false).unwrap(),
            [r"C:\Program\steam.exe", "-x"]
        );
        assert_eq!(
            split_command_with(r#""C:\Program Files\x.exe" y"#, false).unwrap(),
            [r"C:\Program Files\x.exe", "y"]
        );
    }

    #[test]
    fn globs_are_case_insensitive_and_match_the_whole_value() {
        assert!(glob_match("steam", "Steam"));
        assert!(!glob_match("steam", "steamwebhelper"));
        assert!(glob_match("steam_app_*", "steam_app_808910"));
        assert!(glob_match("*Big Picture*", "Steam Big Picture Mode"));
        assert!(glob_match("fire?ox", "firefox"));
        assert!(!glob_match("fire?ox", "fireox"));
        assert!(glob_match("*", ""));
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(!glob_match("a*b*c", "aXXbYY"));
        assert!(glob_match("ÄB", "äb"));
    }

    #[test]
    fn program_names_come_from_the_path() {
        assert_eq!(program_name("/usr/bin/steam"), "steam");
        assert_eq!(program_name(r"C:\Games\Steam.EXE"), "Steam");
        assert_eq!(program_name("firefox"), "firefox");
    }

    #[test]
    fn an_explicit_rule_wins_and_nothing_else_is_tried() {
        let mut a = app("steam -gamepadui");
        a.window.class = Some("steam".into());
        a.window.title = Some("*Big Picture*".into());
        let ws = vec![
            win("win:1", "steam", "Friends List", 300, 600),
            win("win:2", "steam", "Steam Big Picture Mode", 1920, 1080),
            win("win:3", "firefox", "Big Picture", 800, 600),
        ];
        assert_eq!(find_window(&a, &ws, None).unwrap().id, "win:2");
        // the rule matches nothing: no fallback to the program name or a new window
        a.window.title = Some("Nope".into());
        let known: HashSet<String> = HashSet::new();
        assert!(find_window(&a, &ws, Some(&known)).is_none());
    }

    #[test]
    fn without_a_rule_the_program_name_then_the_first_new_window() {
        let a = app("/usr/bin/firefox --new-window");
        let ws = vec![
            win("win:1", "Alacritty", "Terminal", 1000, 700),
            win("win:2", "firefox", "Mozilla Firefox", 1280, 720),
        ];
        // already running: found by the program name
        assert_eq!(find_window(&a, &ws, None).unwrap().id, "win:2");
        // no program-name hit, and not launching: nothing (no guessing for the reuse check)
        let other = app("mygame");
        assert!(find_window(&other, &ws, None).is_none());
        // launching: the first NEW window big enough to be the app
        let mut known: HashSet<String> = ws.iter().map(|w| w.id.clone()).collect();
        let mut after = ws.clone();
        after.push(win("win:3", "SomeSplash", "Loading", 200, 100));
        after.push(win("win:4", "mygame.x86_64", "My Game", 1920, 1080));
        assert_eq!(
            find_window(&other, &after, Some(&known)).unwrap().id,
            "win:4"
        );
        // the existing windows never count while launching
        known.insert("win:4".into());
        known.insert("win:3".into());
        assert!(find_window(&other, &after, Some(&known)).is_none());
    }

    #[test]
    fn the_biggest_candidate_is_the_main_window() {
        let mut a = app("steam");
        a.window.class = Some("steam".into());
        let ws = vec![
            win("win:1", "steam", "Friends", 300, 500),
            win("win:2", "steam", "Steam", 1600, 900),
        ];
        assert_eq!(find_window(&a, &ws, None).unwrap().id, "win:2");
    }

    #[test]
    fn the_environment_loses_the_appimage_runtime_and_keeps_the_session() {
        let vars = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let env = vars(&[
            ("APPDIR", "/tmp/.mount_PyroXYZ"),
            ("APPIMAGE", "/home/u/Pyrovision Host.AppImage"),
            ("ARGV0", "x"),
            ("OWD", "/home/u"),
            (
                "LD_LIBRARY_PATH",
                "/tmp/.mount_PyroXYZ/usr/lib:/tmp/.mount_PyroXYZ/usr/lib64",
            ),
            (
                "XDG_DATA_DIRS",
                "/tmp/.mount_PyroXYZ/usr/share:/usr/local/share:/usr/share",
            ),
            (
                "GSETTINGS_SCHEMA_DIR",
                "/tmp/.mount_PyroXYZ/usr/share/glib-2.0/schemas",
            ),
            ("WEBKIT_DISABLE_DMABUF_RENDERER", "1"),
            ("WAYLAND_DISPLAY", "wayland-1"),
            ("HOME", "/home/u"),
            ("PATH", "/tmp/.mount_PyroXYZ/usr/bin:/usr/bin"),
        ]);
        let mut extra = BTreeMap::new();
        extra.insert("HOME".to_string(), "/elsewhere".to_string());
        extra.insert("MY_FLAG".to_string(), "1".to_string());
        let out: BTreeMap<String, String> = clean_env(env, &extra).into_iter().collect();
        for gone in [
            "APPDIR",
            "APPIMAGE",
            "ARGV0",
            "OWD",
            "LD_LIBRARY_PATH",
            "GSETTINGS_SCHEMA_DIR",
            "WEBKIT_DISABLE_DMABUF_RENDERER",
        ] {
            assert!(!out.contains_key(gone), "{gone} should be gone");
        }
        assert_eq!(out["XDG_DATA_DIRS"], "/usr/local/share:/usr/share");
        assert_eq!(out["PATH"], "/usr/bin");
        assert_eq!(out["WAYLAND_DISPLAY"], "wayland-1");
        // the app's own variables win
        assert_eq!(out["HOME"], "/elsewhere");
        assert_eq!(out["MY_FLAG"], "1");
        // not an AppImage: nothing is stripped except the Host's own variable
        let plain = vars(&[
            ("LD_LIBRARY_PATH", "/opt/x/lib"),
            ("WEBKIT_DISABLE_DMABUF_RENDERER", "1"),
        ]);
        let out: BTreeMap<String, String> =
            clean_env(plain, &BTreeMap::new()).into_iter().collect();
        assert_eq!(out.len(), 1);
        assert_eq!(out["LD_LIBRARY_PATH"], "/opt/x/lib");
        // a path that merely starts with the same letters is not inside the mount
        let near = vars(&[("APPDIR", "/tmp/.mount_a"), ("FOO", "/tmp/.mount_ab/lib")]);
        let out: BTreeMap<String, String> = clean_env(near, &BTreeMap::new()).into_iter().collect();
        assert_eq!(out["FOO"], "/tmp/.mount_ab/lib");
    }

    #[cfg(unix)]
    #[test]
    fn a_program_is_found_in_the_cleaned_path_not_in_the_image() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("pv-resolve-{}", std::process::id()));
        let (image, system) = (base.join("image-bin"), base.join("system-bin"));
        std::fs::create_dir_all(&image).unwrap();
        std::fs::create_dir_all(&system).unwrap();
        let make = |dir: &std::path::Path, name: &str, mode: u32| {
            let f = dir.join(name);
            std::fs::write(&f, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        make(&image, "steam", 0o755); // the copy bundled in the AppImage
        make(&system, "steam", 0o755);
        make(&system, "notexec", 0o644);
        let (i, sy) = (image.to_string_lossy(), system.to_string_lossy());
        // With the image's entry stripped (clean_env), the system copy is the one found
        let hit = resolve_program("steam", &format!("{sy}:/nonexistent")).unwrap();
        assert_eq!(hit, format!("{sy}/steam"));
        // The first entry wins, as a shell would have it
        let hit = resolve_program("steam", &format!("{i}:{sy}")).unwrap();
        assert_eq!(hit, format!("{i}/steam"));
        // Not executable, not there, empty entries (the current directory) are skipped
        assert_eq!(resolve_program("notexec", &sy), None);
        assert_eq!(resolve_program("nothing-here", &format!(":{sy}:")), None);
        // A path is left to the caller
        assert_eq!(
            resolve_program("/usr/bin/x", "").as_deref(),
            Some("/usr/bin/x")
        );
        assert_eq!(resolve_program("./x", "").as_deref(), Some("./x"));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn ids_and_names_are_checked() {
        assert!(valid_id("app:0a1b2c3d"));
        assert!(!valid_id("app:0A1B2C3D"));
        assert!(!valid_id("app:0a1b2c3"));
        assert!(!valid_id("../../etc"));
        assert!(valid_id(&new_id()));
        assert_eq!(slug("Steam Big Picture!"), "steam-big-picture");
        assert_eq!(slug("???"), "app");
    }

    #[test]
    fn a_windows_program_is_looked_up_like_command_does() {
        use std::path::{Path, PathBuf};
        let dirs = [
            PathBuf::from("C:/Games"),
            PathBuf::from("C:/Windows/System32"),
        ];
        let have = |p: &Path| {
            [
                "C:/Games/game.exe",
                "C:/Windows/System32/notepad.exe",
                "C:/Games/tool.bat",
            ]
            // Joined with `\` on Windows, `/` elsewhere
            .contains(&p.to_string_lossy().replace('\\', "/").as_str())
        };
        assert!(found_on_windows("game", &dirs, have));
        assert!(found_on_windows("notepad", &dirs, have));
        assert!(found_on_windows("tool.bat", &dirs, have));
        assert!(!found_on_windows("nosuch", &dirs, have));
        assert!(
            !found_on_windows("tool", &dirs, have),
            "a .bat needs its extension"
        );
        // A path is the OS's to judge
        assert!(found_on_windows(r"D:\x\y.exe", &dirs, have));
        assert!(!found_on_windows("game", &[], have));
    }

    /// A link that `metadata` can't follow (as an App Execution Alias on Windows) still counts.
    #[cfg(unix)]
    #[test]
    fn a_link_that_goes_nowhere_still_counts_as_there() {
        let dir = std::env::temp_dir().join(format!("pv-launch-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let alias = dir.join("wt.exe");
        std::os::unix::fs::symlink(dir.join("nowhere"), &alias).unwrap();
        assert!(!alias.is_file());
        assert!(exists_for_launch(&alias));
        assert!(!exists_for_launch(&dir), "a folder isn't a program");
        assert!(!exists_for_launch(&dir.join("nosuch.exe")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn validation_says_what_is_wrong() {
        let ok = app("steam -gamepadui");
        assert!(validate(&ok).is_ok());
        let msg = |a: &AppEntry| validate(a).unwrap_err().message;
        let mut a = ok.clone();
        a.name = "  ".into();
        assert!(msg(&a).contains("name"));
        a = ok.clone();
        a.command = "".into();
        assert!(msg(&a).contains("empty"));
        a.command = "x 'oops".into();
        assert_eq!(
            msg(&a),
            "A quote in the command isn't closed. Close it, then save."
        );
        a = ok.clone();
        a.start_timeout_s = 1;
        assert!(msg(&a).contains("timeout"));
        a = ok.clone();
        a.env.insert("1BAD".into(), "x".into());
        assert!(msg(&a).contains("1BAD"));
        a = ok.clone();
        a.window.class = Some("x".repeat(201));
        assert!(msg(&a).contains("too long"));
    }

    #[test]
    fn icons_are_png_or_jpeg() {
        assert_eq!(
            image_type(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0]),
            Some("image/png")
        );
        assert_eq!(image_type(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
        assert_eq!(image_type(b"<svg"), None);
    }
}
