//! "Add an app" picker: the installed apps from desktop entries,
//! the Steam library, and the presets the desktop UI offers. The parsing is pure and
//! tested here; reading the disk is Linux-only (Windows lists nothing yet).
//!
//! Nothing here starts a program: the picker only fills the editor, and the user saves.

use crate::launch;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Steam games take a while to open their window (shader caches, launchers).
pub const STEAM_GAME_TIMEOUT_S: u32 = 90;
/// Steam's own client (Big Picture): a cold start is slow too.
pub const STEAM_CLIENT_TIMEOUT_S: u32 = 60;
pub const FLATPAK_STEAM: &str = "com.valvesoftware.Steam";

/// One choice in the picker: what the editor is filled with.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PickerApp {
    /// Stable within one listing: the desktop file stem, `steam:<appid>` or a preset name.
    pub key: String,
    pub name: String,
    pub command: String,
    /// A PNG or JPEG on disk (at most 1 MB), or none.
    pub icon: Option<String>,
    /// Window rule to save with it (the desktop entry's `StartupWMClass`, `steam_app_<id>`).
    pub window_class: Option<String>,
    pub window_title: Option<String>,
    pub start_timeout_s: Option<u32>,
    /// `Terminal=true`: it runs in a terminal and has no window of its own.
    pub terminal: bool,
}

// ---------------------------------------------------------------- desktop entries

/// The fields of a desktop entry the picker uses.
#[derive(Debug, Clone, PartialEq)]
pub struct DesktopApp {
    pub name: String,
    pub exec: String,
    pub icon: Option<String>,
    pub wm_class: Option<String>,
    pub terminal: bool,
}

/// Parse a desktop entry's `[Desktop Entry]` group. `None` for entries that aren't
/// launchable apps: another `Type`, `NoDisplay`/`Hidden`, no `Name` or no `Exec`.
/// Localised keys (`Name[fr]`) are ignored.
pub fn parse_desktop_app(text: &str) -> Option<DesktopApp> {
    let mut in_group = false;
    let (mut name, mut exec, mut icon, mut wm, mut kind) = (None, None, None, None, None);
    let (mut hidden, mut terminal) = (false, false);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_group = line == "[Desktop Entry]";
            continue;
        }
        if !in_group || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim().to_string();
        let yes = v.eq_ignore_ascii_case("true");
        match k.trim() {
            "Name" => name = Some(v),
            "Exec" => exec = Some(v),
            "Icon" => icon = Some(v),
            "StartupWMClass" => wm = Some(v),
            "Type" => kind = Some(v),
            "NoDisplay" | "Hidden" => hidden |= yes,
            "Terminal" => terminal = yes,
            _ => {}
        }
    }
    if hidden || kind.as_deref() != Some("Application") {
        return None;
    }
    let exec = clean_exec(&exec?)?;
    Some(DesktopApp {
        name: name.filter(|n| !n.is_empty())?,
        exec,
        icon: icon.filter(|i| !i.is_empty()),
        wm_class: wm.filter(|w| !w.is_empty()),
        terminal,
    })
}

/// An `Exec=` line as a command for the Host: the field codes (`%f %F %u %U %d %D %n %N
/// %i %c %k %v %m`) and Flatpak's `@@`/`@@u` file markers dropped, `%%` turned into `%`,
/// words re-quoted where needed. `None` if nothing is left or the quoting is broken.
pub fn clean_exec(exec: &str) -> Option<String> {
    let words = launch::split_command_with(exec, true).ok()?;
    let mut out: Vec<String> = Vec::new();
    for w in words {
        if matches!(w.as_str(), "@@" | "@@u") {
            continue;
        }
        if w.len() == 2 && w.starts_with('%') && w != "%%" {
            continue; // a field code on its own
        }
        // A field code inside a word ("--file=%f") goes; "%%" is a literal percent
        let mut s = String::new();
        let mut chars = w.chars();
        while let Some(c) = chars.next() {
            if c == '%' {
                if chars.next() == Some('%') {
                    s.push('%');
                }
            } else {
                s.push(c);
            }
        }
        if !s.is_empty() {
            out.push(s);
        }
    }
    if out.is_empty() {
        return None;
    }
    Some(
        out.iter()
            .map(|w| quote_word(w))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Quote a word for `launch::split_command` when it needs it.
pub fn quote_word(w: &str) -> String {
    let plain = !w.is_empty()
        && w.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=+,@%~".contains(c));
    if plain {
        w.to_string()
    } else {
        format!("'{}'", w.replace('\'', r"'\''"))
    }
}

/// The installed apps from `(file stem, contents)` pairs, the user's directories first (an
/// earlier stem wins), sorted by name. Icons are resolved by `icon` (theme lookup).
pub fn installed_from_entries<I, F>(entries: I, mut icon: F) -> Vec<PickerApp>
where
    I: IntoIterator<Item = (String, String)>,
    F: FnMut(&str) -> Option<PathBuf>,
{
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (stem, text) in entries {
        if !seen.insert(stem.clone()) {
            continue;
        }
        let Some(app) = parse_desktop_app(&text) else {
            continue;
        };
        out.push(PickerApp {
            key: stem,
            icon: app
                .icon
                .as_deref()
                .and_then(&mut icon)
                .map(|p| p.to_string_lossy().into_owned()),
            name: app.name,
            command: app.exec,
            window_class: app.wm_class,
            window_title: None,
            start_timeout_s: None,
            terminal: app.terminal,
        });
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

// ---------------------------------------------------------------- icons

/// Where an icon name is looked up: `<base>/<theme>/<size>/apps/<name>.png` for each base
/// (`~/.local/share/icons`, `~/.icons`, `<XDG_DATA_DIRS>/icons`) and theme, then the
/// pixmaps directories. SVG-only icons are skipped (the TV gets PNG or JPEG).
#[derive(Debug, Clone, Default)]
pub struct IconDirs {
    pub bases: Vec<PathBuf>,
    pub themes: Vec<String>,
    pub pixmaps: Vec<PathBuf>,
}

const ICON_SIZES: &[&str] = &[
    "256x256", "128x128", "512x512", "192x192", "96x96", "64x64", "48x48", "32x32",
];

/// Resolve an `Icon=` value to a PNG of at most 1 MB. `size_of` returns a file's size if it
/// exists (the disk in the app, a map in tests).
pub fn resolve_icon(
    icon: &str,
    dirs: &IconDirs,
    size_of: &dyn Fn(&Path) -> Option<u64>,
) -> Option<PathBuf> {
    let ok = |p: &Path| size_of(p).is_some_and(|s| s > 0 && s <= launch::MAX_ICON_BYTES as u64);
    let p = Path::new(icon);
    if p.is_absolute() {
        let png = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
        return (png && ok(p)).then(|| p.to_path_buf());
    }
    if icon.contains('/') || icon.contains("..") {
        return None;
    }
    let file = format!("{icon}.png");
    for base in &dirs.bases {
        for theme in &dirs.themes {
            for size in ICON_SIZES {
                let c = base.join(theme).join(size).join("apps").join(&file);
                if ok(&c) {
                    return Some(c);
                }
            }
        }
    }
    dirs.pixmaps.iter().map(|d| d.join(&file)).find(|c| ok(c))
}

// ---------------------------------------------------------------- Steam

/// Library folders from `steamapps/libraryfolders.vdf` (`"path"  "/mnt/games/SteamLibrary"`).
pub fn parse_library_folders(vdf: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for line in vdf.lines() {
        let parts = vdf_strings(line);
        if parts.len() == 2 && parts[0].eq_ignore_ascii_case("path") && !parts[1].is_empty() {
            let p = PathBuf::from(parts[1].replace("\\\\", "\\"));
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// The quoted strings of one VDF line.
fn vdf_strings(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut s = String::new();
            let mut escaped = false;
            for c in chars.by_ref() {
                if escaped {
                    s.push(c);
                    escaped = false;
                } else if c == '\\' {
                    s.push(c);
                    escaped = true;
                } else if c == '"' {
                    break;
                } else {
                    s.push(c);
                }
            }
            out.push(s);
        }
    }
    out
}

/// `(appid, name)` from an `appmanifest_<id>.acf`, or `None` for tools that aren't games
/// (Proton, the Steam Linux Runtime, Steamworks redistributables).
pub fn parse_app_manifest(acf: &str) -> Option<(u32, String)> {
    let (mut id, mut name) = (None, None);
    for line in acf.lines() {
        let parts = vdf_strings(line);
        if parts.len() != 2 {
            continue;
        }
        match parts[0].to_ascii_lowercase().as_str() {
            "appid" if id.is_none() => id = parts[1].parse::<u32>().ok(),
            "name" if name.is_none() => name = Some(parts[1].clone()),
            _ => {}
        }
    }
    let (id, name) = (id?, name.filter(|n| !n.trim().is_empty())?);
    let tool = name.starts_with("Proton")
        || name.starts_with("Steam Linux Runtime")
        || name.starts_with("Steamworks Common Redistributables")
        || id == 228980;
    (!tool).then_some((id, name))
}

/// The command that starts Steam: `steam`, or Flatpak Steam (which has no `steam` in PATH).
fn steam_command(flatpak: bool) -> &'static str {
    if flatpak {
        "flatpak run com.valvesoftware.Steam"
    } else {
        "steam"
    }
}

/// A Steam game: started through Steam, its window is `steam_app_<id>` (games are not
/// children of Steam, so the program-name rule can't find them).
pub fn steam_game(id: u32, name: &str, flatpak: bool, icon: Option<PathBuf>) -> PickerApp {
    PickerApp {
        key: format!("steam:{id}"),
        name: name.to_string(),
        command: format!("{} steam://rungameid/{id}", steam_command(flatpak)),
        icon: icon.map(|p| p.to_string_lossy().into_owned()),
        window_class: Some(format!("steam_app_{id}")),
        window_title: None,
        start_timeout_s: Some(STEAM_GAME_TIMEOUT_S),
        terminal: false,
    }
}

/// Steam Big Picture: Steam's own window, class `steam`, title containing "Big Picture".
pub fn steam_big_picture(flatpak: bool) -> PickerApp {
    PickerApp {
        key: "preset:steam-big-picture".into(),
        name: "Steam Big Picture".into(),
        command: format!("{} -gamepadui", steam_command(flatpak)),
        icon: None,
        window_class: Some("steam".into()),
        window_title: Some("*Big Picture*".into()),
        start_timeout_s: Some(STEAM_CLIENT_TIMEOUT_S),
        terminal: false,
    }
}

/// Steam's cover art for a game, if it is a PNG/JPEG of at most 1 MB.
pub fn steam_icon(root: &Path, id: u32, size_of: &dyn Fn(&Path) -> Option<u64>) -> Option<PathBuf> {
    let cache = root.join("appcache").join("librarycache");
    [
        cache.join(format!("{id}_icon.jpg")),
        cache.join(format!("{id}_library_600x900.jpg")),
        cache.join(format!("{id}_header.jpg")),
        cache.join(id.to_string()).join("library_600x900.jpg"),
        cache.join(id.to_string()).join("header.jpg"),
    ]
    .into_iter()
    .find(|p| size_of(p).is_some_and(|s| s > 0 && s <= launch::MAX_ICON_BYTES as u64))
}

/// What the Steam tab shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SteamLibrary {
    /// A Steam installation was found.
    pub found: bool,
    /// It is the Flatpak one (commands use `flatpak run`).
    pub flatpak: bool,
    pub big_picture: Option<PickerApp>,
    pub games: Vec<PickerApp>,
}

/// A Steam installation's games from the texts of its `appmanifest_*.acf` files (already
/// read from every library folder); pure so the filtering, dedup and sorting are testable.
pub fn steam_library_from(
    flatpak: bool,
    manifests: Vec<String>,
    mut icon: impl FnMut(u32) -> Option<PathBuf>,
) -> SteamLibrary {
    let mut games: Vec<PickerApp> = Vec::new();
    for text in manifests {
        if let Some((id, name)) = parse_app_manifest(&text) {
            if games.iter().any(|g| g.key == format!("steam:{id}")) {
                continue;
            }
            games.push(steam_game(id, &name, flatpak, icon(id)));
        }
    }
    games.sort_by_key(|g| g.name.to_lowercase());
    SteamLibrary {
        found: true,
        flatpak,
        big_picture: Some(steam_big_picture(flatpak)),
        games,
    }
}

// ---------------------------------------------------------------- reading the disk

fn file_size(p: &Path) -> Option<u64> {
    std::fs::metadata(p)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
}

#[cfg(target_os = "linux")]
fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

#[cfg(target_os = "linux")]
fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".local/share")))
}

#[cfg(target_os = "linux")]
fn system_data_dirs() -> Vec<PathBuf> {
    std::env::var("XDG_DATA_DIRS")
        .unwrap_or_else(|_| "/usr/local/share:/usr/share".into())
        .split(':')
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Icon directories on this machine: hicolor (where apps install their icons) and the
/// Flatpak exports, then pixmaps.
#[cfg(target_os = "linux")]
pub fn icon_dirs() -> IconDirs {
    let mut bases = Vec::new();
    if let Some(d) = data_home() {
        bases.push(d.join("icons"));
        bases.push(d.join("flatpak/exports/share/icons"));
    }
    if let Some(h) = home() {
        bases.push(h.join(".icons"));
    }
    bases.extend(system_data_dirs().into_iter().map(|d| d.join("icons")));
    bases.push(PathBuf::from("/var/lib/flatpak/exports/share/icons"));
    IconDirs {
        bases,
        themes: vec!["hicolor".into()],
        pixmaps: vec![
            PathBuf::from("/usr/share/pixmaps"),
            PathBuf::from("/usr/local/share/pixmaps"),
        ],
    }
}

/// The installed apps (desktop entries in the usual directories, the user's first).
#[cfg(target_os = "linux")]
pub fn installed_apps() -> Vec<PickerApp> {
    let mut entries = Vec::new();
    for dir in crate::platform::linux::desktop_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "desktop"))
            .collect();
        files.sort();
        for f in files {
            let stem = f
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if let Ok(text) = std::fs::read_to_string(&f) {
                entries.push((stem, text));
            }
        }
    }
    let dirs = icon_dirs();
    installed_from_entries(entries, |name| resolve_icon(name, &dirs, &file_size))
}

#[cfg(not(target_os = "linux"))]
pub fn installed_apps() -> Vec<PickerApp> {
    Vec::new() // Windows: Start menu shortcuts, not done yet
}

/// Steam roots: the native install (`~/.local/share/Steam`, `~/.steam/steam`), then
/// Flatpak Steam (`~/.var/app/com.valvesoftware.Steam/.local/share/Steam`).
#[cfg(target_os = "linux")]
fn steam_roots() -> Vec<(PathBuf, bool)> {
    let Some(h) = home() else { return Vec::new() };
    vec![
        (h.join(".local/share/Steam"), false),
        (h.join(".steam/steam"), false),
        (
            h.join(".var/app")
                .join(FLATPAK_STEAM)
                .join(".local/share/Steam"),
            true,
        ),
    ]
}

/// The Steam library: the first Steam installation found (native before Flatpak), its
/// library folders and their `appmanifest_*.acf`.
#[cfg(target_os = "linux")]
pub fn steam_library() -> SteamLibrary {
    for (root, flatpak) in steam_roots() {
        let steamapps = root.join("steamapps");
        if !steamapps.is_dir() {
            continue;
        }
        let mut libs = vec![root.clone()];
        if let Ok(vdf) = std::fs::read_to_string(steamapps.join("libraryfolders.vdf")) {
            for p in parse_library_folders(&vdf) {
                if !libs.contains(&p) {
                    libs.push(p);
                }
            }
        }
        let mut manifests = Vec::new();
        for lib in libs {
            let Ok(rd) = std::fs::read_dir(lib.join("steamapps")) else {
                continue;
            };
            let mut files: Vec<PathBuf> = rd
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("appmanifest_") && n.ends_with(".acf"))
                })
                .collect();
            files.sort();
            for f in files {
                if let Ok(t) = std::fs::read_to_string(&f) {
                    manifests.push(t);
                }
            }
        }
        return steam_library_from(flatpak, manifests, |id| steam_icon(&root, id, &file_size));
    }
    SteamLibrary::default()
}

#[cfg(not(target_os = "linux"))]
pub fn steam_library() -> SteamLibrary {
    SteamLibrary::default() // Windows: registry + libraryfolders.vdf, not done yet
}

/// Read an icon the picker returned, as `(bytes, content type)`. Only PNG or JPEG of at
/// most 1 MB; the caller makes sure the path came from a picker listing.
pub fn read_icon(path: &Path) -> Option<(Vec<u8>, &'static str)> {
    if file_size(path)? > launch::MAX_ICON_BYTES as u64 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mime = launch::image_type(&bytes)?;
    Some((bytes, mime))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn exec_field_codes_are_dropped() {
        assert_eq!(clean_exec("firefox %u").as_deref(), Some("firefox"));
        assert_eq!(
            clean_exec("/usr/bin/code --unity-launch %F").as_deref(),
            Some("/usr/bin/code --unity-launch")
        );
        assert_eq!(
            clean_exec("app --file=%f -x").as_deref(),
            Some("app --file= -x")
        );
        assert_eq!(clean_exec("printf 100%%").as_deref(), Some("printf 100%"));
        assert_eq!(
            clean_exec("/usr/bin/flatpak run --branch=stable --arch=x86_64 --command=obs com.obsproject.Studio @@u %U @@")
                .as_deref(),
            Some("/usr/bin/flatpak run --branch=stable --arch=x86_64 --command=obs com.obsproject.Studio")
        );
        assert_eq!(
            clean_exec("\"/opt/My App/app\" %i %c").as_deref(),
            Some("'/opt/My App/app'")
        );
        assert_eq!(clean_exec("%U"), None);
        assert_eq!(clean_exec("broken \"quote"), None);
        // Re-quoted words split back to the same argv
        let cmd = clean_exec("env 'A=b c' prog %f").unwrap();
        assert_eq!(
            launch::split_command(&cmd).unwrap(),
            vec!["env", "A=b c", "prog"]
        );
    }

    #[test]
    fn desktop_entries() {
        let e = parse_desktop_app(
            "[Desktop Entry]\nType=Application\nName=Firefox\nName[fr]=Firefox FR\nExec=firefox %u\nIcon=firefox\nStartupWMClass=firefox\n\n[Desktop Action new-window]\nName=New Window\nExec=firefox --new-window %u\n",
        )
        .unwrap();
        assert_eq!(e.name, "Firefox");
        assert_eq!(e.exec, "firefox");
        assert_eq!(e.icon.as_deref(), Some("firefox"));
        assert_eq!(e.wm_class.as_deref(), Some("firefox"));
        assert!(!e.terminal);
        let t = parse_desktop_app(
            "[Desktop Entry]\nType=Application\nName=htop\nExec=htop\nTerminal=true\n",
        )
        .unwrap();
        assert!(t.terminal);
        assert!(t.icon.is_none());
        for skip in [
            "[Desktop Entry]\nType=Application\nName=X\nExec=x\nNoDisplay=true\n",
            "[Desktop Entry]\nType=Application\nName=X\nExec=x\nHidden=true\n",
            "[Desktop Entry]\nType=Link\nName=X\nURL=https://x\n",
            "[Desktop Entry]\nType=Application\nName=X\n",
            "[Desktop Entry]\nType=Application\nExec=x\n",
            "[Something Else]\nType=Application\nName=X\nExec=x\n",
        ] {
            assert!(parse_desktop_app(skip).is_none(), "{skip}");
        }
    }

    #[test]
    fn installed_list_dedups_by_stem_and_sorts() {
        let entries = vec![
            (
                "zed".to_string(),
                "[Desktop Entry]\nType=Application\nName=Zed\nExec=zed %F\nIcon=zed\n".to_string(),
            ),
            (
                "firefox".to_string(),
                "[Desktop Entry]\nType=Application\nName=Firefox (mine)\nExec=firefox\n"
                    .to_string(),
            ),
            (
                "firefox".to_string(),
                "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox %u\n".to_string(),
            ),
            (
                "hidden".to_string(),
                "[Desktop Entry]\nType=Application\nName=H\nExec=h\nNoDisplay=true\n".to_string(),
            ),
        ];
        let apps = installed_from_entries(entries, |n| {
            (n == "zed").then(|| PathBuf::from("/icons/zed.png"))
        });
        let names: Vec<_> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["Firefox (mine)", "Zed"]);
        assert_eq!(apps[1].icon.as_deref(), Some("/icons/zed.png"));
        assert_eq!(apps[1].command, "zed");
        assert_eq!(apps[0].key, "firefox");
    }

    fn sizes(map: &[(&str, u64)]) -> impl Fn(&Path) -> Option<u64> {
        let m: HashMap<PathBuf, u64> = map.iter().map(|(p, s)| (PathBuf::from(p), *s)).collect();
        move |p: &Path| m.get(p).copied()
    }

    // Icon themes are a Linux desktop's (paths joined with `/`)
    #[cfg(unix)]
    #[test]
    fn icons_resolve_through_the_theme_then_pixmaps() {
        let dirs = IconDirs {
            bases: vec![
                PathBuf::from("/home/u/.local/share/icons"),
                PathBuf::from("/usr/share/icons"),
            ],
            themes: vec!["hicolor".into()],
            pixmaps: vec![PathBuf::from("/usr/share/pixmaps")],
        };
        let fs = sizes(&[
            ("/usr/share/icons/hicolor/48x48/apps/steam.png", 4000),
            ("/usr/share/icons/hicolor/256x256/apps/steam.png", 40_000),
            (
                "/home/u/.local/share/icons/hicolor/64x64/apps/mine.png",
                900,
            ),
            ("/usr/share/pixmaps/old.png", 1000),
            ("/usr/share/icons/hicolor/256x256/apps/huge.png", 3_000_000),
            ("/opt/app/icon.png", 10),
            ("/opt/app/icon.svg", 10),
        ]);
        let r = |n: &str| resolve_icon(n, &dirs, &fs).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(
            r("steam").as_deref(),
            Some("/usr/share/icons/hicolor/256x256/apps/steam.png")
        );
        assert_eq!(
            r("mine").as_deref(),
            Some("/home/u/.local/share/icons/hicolor/64x64/apps/mine.png")
        );
        assert_eq!(r("old").as_deref(), Some("/usr/share/pixmaps/old.png"));
        assert_eq!(r("huge"), None); // over 1 MB
        assert_eq!(r("svgonly"), None);
        assert_eq!(r("/opt/app/icon.png").as_deref(), Some("/opt/app/icon.png"));
        assert_eq!(r("/opt/app/icon.svg"), None);
        assert_eq!(r("../../etc/passwd"), None);
    }

    const VDF: &str = r#""libraryfolders"
{
	"0"
	{
		"path"		"/home/u/.local/share/Steam"
		"label"		""
		"apps"
		{
			"228980"		"0"
			"1145350"		"8851357263"
		}
	}
	"1"
	{
		"path"		"/mnt/games/SteamLibrary"
	}
}
"#;

    fn acf(id: u32, name: &str) -> String {
        format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"universe\"\t\t\"1\"\n\t\"name\"\t\t\"{name}\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"UserConfig\"\n\t{{\n\t\t\"name\"\t\t\"other\"\n\t}}\n}}\n")
    }

    #[test]
    fn steam_library_folders_and_manifests() {
        assert_eq!(
            parse_library_folders(VDF),
            vec![
                PathBuf::from("/home/u/.local/share/Steam"),
                PathBuf::from("/mnt/games/SteamLibrary")
            ]
        );
        assert_eq!(
            parse_app_manifest(&acf(1145350, "Hades II")),
            Some((1145350, "Hades II".into()))
        );
        assert_eq!(
            parse_app_manifest(&acf(1493710, "Proton Experimental")),
            None
        );
        assert_eq!(
            parse_app_manifest(&acf(1628350, "Steam Linux Runtime 3.0 (sniper)")),
            None
        );
        assert_eq!(
            parse_app_manifest(&acf(228980, "Steamworks Common Redistributables")),
            None
        );
        assert_eq!(
            parse_app_manifest("\"AppState\"\n{\n\"name\" \"x\"\n}"),
            None
        );
        assert_eq!(
            parse_app_manifest(&acf(5, "Quote \\\"Game\\\"")).map(|g| g.0),
            Some(5)
        );
    }

    #[test]
    fn steam_games_and_presets() {
        let lib = steam_library_from(
            false,
            vec![
                acf(808910, "Star Wars Episode I: Racer"),
                acf(1145350, "Hades II"),
                acf(1145350, "Hades II"),
                acf(1493710, "Proton 9.0"),
            ],
            |id| {
                (id == 1145350).then(|| PathBuf::from("/s/appcache/librarycache/1145350_icon.jpg"))
            },
        );
        assert!(lib.found);
        let names: Vec<_> = lib.games.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, vec!["Hades II", "Star Wars Episode I: Racer"]);
        let hades = &lib.games[0];
        assert_eq!(hades.command, "steam steam://rungameid/1145350");
        assert_eq!(hades.window_class.as_deref(), Some("steam_app_1145350"));
        assert_eq!(hades.start_timeout_s, Some(STEAM_GAME_TIMEOUT_S));
        assert!(hades.icon.is_some());
        let bp = lib.big_picture.unwrap();
        assert_eq!(bp.command, "steam -gamepadui");
        assert_eq!(bp.window_class.as_deref(), Some("steam"));
        assert_eq!(bp.window_title.as_deref(), Some("*Big Picture*"));

        let flat = steam_library_from(true, vec![acf(1, "A")], |_| None);
        assert_eq!(
            flat.games[0].command,
            "flatpak run com.valvesoftware.Steam steam://rungameid/1"
        );
        assert_eq!(
            flat.big_picture.unwrap().command,
            "flatpak run com.valvesoftware.Steam -gamepadui"
        );
        // The commands pass the Host's own validation
        let e = crate::model::AppEntry::new("A", &flat.games[0].command);
        assert!(launch::validate(&e).is_ok());
    }

    #[test]
    fn steam_icons_pick_a_small_image() {
        let fs = sizes(&[
            ("/s/appcache/librarycache/7_icon.jpg", 0),
            ("/s/appcache/librarycache/7_library_600x900.jpg", 2_000_000),
            ("/s/appcache/librarycache/7/header.jpg", 50_000),
        ]);
        assert_eq!(
            steam_icon(Path::new("/s"), 7, &fs),
            Some(PathBuf::from("/s/appcache/librarycache/7/header.jpg"))
        );
        assert_eq!(steam_icon(Path::new("/s"), 8, &fs), None);
    }

    // POSIX shell quoting; Windows splits command lines its own way
    #[cfg(unix)]
    #[test]
    fn words_are_quoted_only_when_needed() {
        assert_eq!(quote_word("steam://rungameid/5"), "steam://rungameid/5");
        assert_eq!(quote_word("a b"), "'a b'");
        assert_eq!(quote_word("it's"), r"'it'\''s'");
        assert_eq!(
            launch::split_command(&quote_word("it's")).unwrap(),
            vec!["it's"]
        );
    }
}
