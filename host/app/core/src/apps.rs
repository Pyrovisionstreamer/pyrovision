//! Friendly program names: the application's own name ("Discord"), not the window title
//! ("#politics | Pub Light - Discord"), which stays available as a second line.
//!
//! Linux resolution order for a window:
//! 1. a terminal window is named after the tool running in it ("Claude Code", "Neovim"),
//!    found from the process tree by the platform layer and passed in as `tool`;
//! 2. the `Name=` of the matching desktop entry (by file name, `StartupWMClass` or the
//!    `Exec` program);
//! 3. the window class tidied up ("org.gnome.Nautilus" -> "Nautilus");
//! 4. the window title, for windows with no class at all (some games).

use std::collections::HashMap;

/// Desktop entries indexed by the strings a window class can match. Keys are lowercase.
#[derive(Debug, Default, Clone)]
pub struct DesktopIndex {
    by_key: HashMap<String, String>,
}

impl DesktopIndex {
    /// Builds the index from `(file stem, file contents)` pairs. Earlier entries win, so
    /// pass the user's directory before the system ones.
    pub fn from_entries<I: IntoIterator<Item = (String, String)>>(entries: I) -> Self {
        let mut idx = DesktopIndex::default();
        for (stem, text) in entries {
            let Some(entry) = parse_entry(&text) else {
                continue;
            };
            idx.add(&stem, &entry.name);
            if let Some(wm) = &entry.wm_class {
                idx.add(wm, &entry.name);
            }
        }
        idx
    }

    /// Same, with the `Exec` program as the weakest key: a window whose class is the
    /// binary name still resolves, but never beats a file name or `StartupWMClass`.
    pub fn from_entries_with_exec<I: IntoIterator<Item = (String, String)>>(entries: I) -> Self {
        let entries: Vec<(String, String)> = entries.into_iter().collect();
        let mut idx = Self::from_entries(entries.iter().cloned());
        for (_, text) in &entries {
            if let Some(entry) = parse_entry(text) {
                if let Some(exec) = &entry.exec_program {
                    idx.add(exec, &entry.name);
                }
            }
        }
        idx
    }

    fn add(&mut self, key: &str, name: &str) {
        let key = key.trim().to_lowercase();
        if !key.is_empty() {
            self.by_key.entry(key).or_insert_with(|| name.to_string());
        }
    }

    pub fn lookup(&self, class: &str) -> Option<&str> {
        self.by_key
            .get(&class.trim().to_lowercase())
            .map(|s| s.as_str())
    }

    pub fn len(&self) -> usize {
        self.by_key.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }
}

struct Entry {
    name: String,
    wm_class: Option<String>,
    exec_program: Option<String>,
}

/// The fields we need from a desktop entry's `[Desktop Entry]` group. Localised names
/// (`Name[fr]=`) are ignored; entries that are hidden or not applications are skipped.
fn parse_entry(text: &str) -> Option<Entry> {
    let mut in_group = false;
    let (mut name, mut wm_class, mut exec, mut kind) = (None, None, None, None);
    let mut hidden = false;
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
        let v = v.trim();
        match k.trim() {
            "Name" => name = Some(v.to_string()),
            "StartupWMClass" => wm_class = Some(v.to_string()),
            "Exec" => exec = Some(v.to_string()),
            "Type" => kind = Some(v.to_string()),
            "Hidden" => hidden = v.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }
    if hidden || kind.as_deref().is_some_and(|k| k != "Application") {
        return None;
    }
    let name = name.filter(|n| !n.is_empty())?;
    Some(Entry {
        name,
        wm_class: wm_class.filter(|w| !w.is_empty()),
        exec_program: exec.and_then(|e| exec_program(&e)),
    })
}

/// The program name of an `Exec=` line: first word, no path, skipping `env VAR=x` and
/// wrappers like `flatpak run`.
fn exec_program(exec: &str) -> Option<String> {
    let mut words = exec.split_whitespace().peekable();
    while let Some(w) = words.next() {
        let base = w.trim_matches('"').rsplit('/').next().unwrap_or(w);
        match base {
            "env" => {
                while words.peek().is_some_and(|n| n.contains('=')) {
                    words.next();
                }
            }
            "flatpak" => {
                // `flatpak run [--opts] org.x.App`: the app id is the program
                let mut rest = words
                    .by_ref()
                    .skip_while(|w| *w == "run" || w.starts_with('-'));
                return rest.next().map(|w| w.to_string());
            }
            "gtk-launch" | "sh" | "bash" | "uwsm" | "uwsm-app" => {}
            "" => {}
            _ if base.starts_with('%') || base.starts_with('-') => {}
            _ => return Some(base.to_string()),
        }
    }
    None
}

/// Tidies a window class or executable name into something readable:
/// `org.gnome.Nautilus` -> `Nautilus`, `steam_app_808910` -> `Steam app 808910`,
/// `AzerothSurvivor` stays as is.
pub fn prettify_class(class: &str) -> String {
    let mut s = class.trim().to_string();
    if s.len() > 4 && s[s.len() - 4..].eq_ignore_ascii_case(".exe") {
        s.truncate(s.len() - 4);
    }
    const TLDS: &[&str] = &[
        "org", "com", "io", "net", "dev", "app", "de", "fr", "me", "ca",
    ];
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() >= 3 && TLDS.contains(&parts[0].to_lowercase().as_str()) {
        s = parts[parts.len() - 1].to_string();
    }
    let words: Vec<String> = s
        .split(|c: char| c == '-' || c == '_' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .enumerate()
        .map(|(i, w)| {
            let all_lower = w.chars().all(|c| !c.is_uppercase());
            let mut cs = w.chars();
            match cs.next() {
                Some(first) if all_lower && i == 0 => {
                    first.to_uppercase().collect::<String>() + cs.as_str()
                }
                _ => w.to_string(),
            }
        })
        .collect();
    words.join(" ")
}

/// A window title for display: leading symbols such as the spinner Claude Code puts in front
/// of its title ("◑ name", changing every few seconds) are dropped. ASCII punctuation stays:
/// "#politics" is a real title.
pub fn clean_title(title: &str) -> String {
    title
        .trim_start_matches(|c: char| c.is_whitespace() || (!c.is_ascii() && !c.is_alphanumeric()))
        .trim()
        .to_string()
}

/// Terminal emulators: their windows are named after the tool running inside.
pub fn is_terminal(comm: &str) -> bool {
    matches!(
        comm.to_lowercase().as_str(),
        "foot"
            | "footclient"
            | "alacritty"
            | "kitty"
            | "ghostty"
            | "wezterm-gui"
            | "wezterm"
            | "gnome-terminal-"
            | "gnome-terminal-server"
            | "konsole"
            | "xterm"
            | "st"
            | "urxvt"
            | "terminator"
            | "tilix"
            | "xfce4-terminal"
            | "ptyxis"
            | "kgx"
            | "rio"
            | "contour"
    )
}

/// Interactive shells, which a terminal's foreground tool runs under.
pub fn is_shell(comm: &str) -> bool {
    matches!(
        comm.to_lowercase().as_str(),
        "bash"
            | "zsh"
            | "fish"
            | "sh"
            | "dash"
            | "nu"
            | "xonsh"
            | "tcsh"
            | "ksh"
            | "login"
            | "tmux"
            | "tmux: client"
            | "screen"
            | "sudo"
    )
}

/// A readable name for a terminal tool's process name.
pub fn tool_name(comm: &str) -> String {
    match comm.to_lowercase().as_str() {
        "claude" => "Claude Code".into(),
        "nvim" => "Neovim".into(),
        "vim" | "vi" => "Vim".into(),
        "btop" | "htop" | "top" | "btm" => comm.to_lowercase(),
        "lazygit" => "Lazygit".into(),
        "yazi" => "Yazi".into(),
        "ranger" => "Ranger".into(),
        "weechat" => "WeeChat".into(),
        "irssi" => "irssi".into(),
        "mpv" => "mpv".into(),
        "cmus" => "cmus".into(),
        "ssh" => "SSH".into(),
        _ => prettify_class(comm),
    }
}

/// Picks the foreground tool under a terminal. `children` maps a pid to its child pids and
/// `comm` gives a process name. Shells are looked through; the shallowest non-shell
/// process wins, and none means a plain shell prompt.
pub fn foreground_tool(
    terminal_pid: u32,
    children: &HashMap<u32, Vec<u32>>,
    comm: &dyn Fn(u32) -> Option<String>,
) -> Option<String> {
    let mut level = vec![terminal_pid];
    for _ in 0..6 {
        let mut next = Vec::new();
        let mut found: Vec<String> = Vec::new();
        for pid in &level {
            let mut kids = children.get(pid).cloned().unwrap_or_default();
            kids.sort_unstable();
            for kid in kids {
                let Some(name) = comm(kid) else { continue };
                if is_shell(&name) {
                    next.push(kid);
                } else {
                    found.push(name);
                }
            }
        }
        if let Some(first) = found.into_iter().next() {
            return Some(first);
        }
        if next.is_empty() {
            return None;
        }
        level = next;
    }
    None
}

/// The friendly name of a window.
pub fn friendly_name(class: &str, title: &str, index: &DesktopIndex, tool: Option<&str>) -> String {
    if let Some(tool) = tool {
        return tool_name(tool);
    }
    // No class at all (some games), or Steam's "steam_app_<id>": the title is the only name
    let steam_game = class
        .strip_prefix("steam_app_")
        .is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()));
    if class.trim().is_empty() || steam_game {
        return title.trim().to_string();
    }
    if let Some(name) = index.lookup(class) {
        return name.to_string();
    }
    let pretty = prettify_class(class);
    if pretty.is_empty() {
        title.trim().to_string()
    } else {
        pretty
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, extra: &str) -> String {
        format!("[Desktop Entry]\nType=Application\nName={name}\nName[fr]=Nom\n{extra}\n[Desktop Action x]\nName=Not this\n")
    }

    #[test]
    fn desktop_entries_match_by_file_stem_wm_class_and_exec() {
        let idx = DesktopIndex::from_entries_with_exec([
            (
                "Discord".to_string(),
                entry("Discord", "Exec=/opt/discord/Discord %U"),
            ),
            (
                "org.gnome.Nautilus".to_string(),
                entry("Files", "Exec=nautilus --new-window %U"),
            ),
            (
                "steam".to_string(),
                entry(
                    "Steam",
                    "StartupWMClass=Steam\nExec=/usr/bin/steam-runtime %U",
                ),
            ),
            (
                "firefox".to_string(),
                entry("Firefox", "Exec=env MOZ_ENABLE=1 firefox %u"),
            ),
        ]);
        assert_eq!(idx.lookup("discord"), Some("Discord")); // stem, case-insensitive
        assert_eq!(idx.lookup("org.gnome.Nautilus"), Some("Files"));
        assert_eq!(idx.lookup("nautilus"), Some("Files")); // Exec program
        assert_eq!(idx.lookup("Steam"), Some("Steam")); // StartupWMClass
        assert_eq!(idx.lookup("firefox"), Some("Firefox"));
        assert_eq!(idx.lookup("nope"), None);
    }

    #[test]
    fn earlier_entries_win_and_unwanted_ones_are_skipped() {
        let idx = DesktopIndex::from_entries([
            ("a".to_string(), entry("User's", "StartupWMClass=app")),
            ("b".to_string(), entry("System's", "StartupWMClass=app")),
            (
                "hidden".to_string(),
                "[Desktop Entry]\nType=Application\nName=Hidden\nHidden=true\n".to_string(),
            ),
            (
                "link".to_string(),
                "[Desktop Entry]\nType=Link\nName=Link\n".to_string(),
            ),
        ]);
        assert_eq!(idx.lookup("app"), Some("User's"));
        assert_eq!(idx.lookup("hidden"), None);
        assert_eq!(idx.lookup("link"), None);
    }

    #[test]
    fn exec_wrappers_are_skipped() {
        assert_eq!(
            exec_program("env A=1 B=2 /usr/bin/foo --x"),
            Some("foo".into())
        );
        assert_eq!(
            exec_program("flatpak run --branch=stable org.x.App @@u %U"),
            Some("org.x.App".into())
        );
        assert_eq!(exec_program("/usr/bin/steam %U"), Some("steam".into()));
        assert_eq!(exec_program("%U"), None);
    }

    #[test]
    fn classes_are_tidied() {
        assert_eq!(prettify_class("org.gnome.Nautilus"), "Nautilus");
        assert_eq!(prettify_class("org.omarchy.agent"), "Agent");
        assert_eq!(prettify_class("steam_app_808910"), "Steam app 808910");
        assert_eq!(prettify_class("AzerothSurvivor"), "AzerothSurvivor");
        assert_eq!(prettify_class("discord"), "Discord");
        assert_eq!(prettify_class("Code.exe"), "Code");
        assert_eq!(prettify_class("Discord.EXE"), "Discord");
        assert_eq!(prettify_class("brave-browser"), "Brave browser");
    }

    #[test]
    fn titles_lose_a_leading_status_glyph_only() {
        assert_eq!(
            clean_title("◑ Pyrowave-tv-plan-prompt"),
            "Pyrowave-tv-plan-prompt"
        );
        assert_eq!(clean_title("✳ Claude Code"), "Claude Code");
        assert_eq!(
            clean_title("#politics | Pub Light - Discord"),
            "#politics | Pub Light - Discord"
        );
        assert_eq!(clean_title("Ünïcode title"), "Ünïcode title");
        assert_eq!(clean_title("  plain  "), "plain");
    }

    #[test]
    fn friendly_name_order() {
        let idx = DesktopIndex::from_entries([("discord".to_string(), entry("Discord", ""))]);
        let title = "#politics | Pub Light - Discord";
        assert_eq!(friendly_name("discord", title, &idx, None), "Discord");
        assert_eq!(friendly_name("org.omarchy.agent", "x", &idx, None), "Agent");
        assert_eq!(
            friendly_name("org.omarchy.agent", "x", &idx, Some("claude")),
            "Claude Code"
        );
        // no class at all: the title is all there is
        assert_eq!(
            friendly_name("", "Azeroth Survivors", &idx, None),
            "Azeroth Survivors"
        );
        assert_eq!(
            friendly_name("steam_app_808910", "Star Wars Racer", &idx, None),
            "Star Wars Racer"
        );
        assert_eq!(friendly_name("steam_app_x", "t", &idx, None), "Steam app x");
    }

    #[test]
    fn terminal_tool_is_found_through_shells() {
        let comms: HashMap<u32, &str> = [
            (1, "foot"),
            (2, "claude"),
            (3, "bash"),
            (4, "btop"),
            (5, "cut"),
            (6, "fish"),
        ]
        .into();
        let name = |p: u32| comms.get(&p).map(|s| s.to_string());
        // foot -> claude -> (bash -> cut): the tool is the shallowest non-shell
        let kids: HashMap<u32, Vec<u32>> = [(1, vec![2]), (2, vec![3]), (3, vec![5])].into();
        assert_eq!(foreground_tool(1, &kids, &name), Some("claude".into()));
        // foot -> bash -> btop
        let kids: HashMap<u32, Vec<u32>> = [(1, vec![3]), (3, vec![4])].into();
        assert_eq!(foreground_tool(1, &kids, &name), Some("btop".into()));
        // foot -> fish: just a prompt
        let kids: HashMap<u32, Vec<u32>> = [(1, vec![6])].into();
        assert_eq!(foreground_tool(1, &kids, &name), None);
        assert!(is_terminal("foot") && !is_terminal("discord"));
        assert_eq!(tool_name("claude"), "Claude Code");
        assert_eq!(tool_name("nvim"), "Neovim");
    }
}
