//! Command lines whose errors never carry a secret. An argument that holds one (an app's
//! environment value) is marked where it is built: the program gets it as it is, while error
//! text, and the logs and screens that show it, get `<redacted>` in its place. Its values are
//! also removed from what the program printed, in case the program echoes its arguments.
//!
//! Shared by `linux/` and `windows.rs`, and compiled on every OS so the Windows command
//! lines can be tested here.

use std::fmt;

/// What a secret argument looks like in errors.
pub const REDACTED: &str = "<redacted>";

/// One argument of a command the platform runs.
#[derive(Clone, PartialEq, Eq)]
pub struct CmdArg {
    value: String,
    /// How errors show it; `None`: as it is.
    shown: Option<String>,
    /// Text in it that errors must never contain, even from the program's own output.
    secrets: Vec<String>,
}

impl CmdArg {
    pub fn plain(value: impl Into<String>) -> CmdArg {
        CmdArg {
            value: value.into(),
            shown: None,
            secrets: Vec::new(),
        }
    }

    /// A secret: passed as it is, shown as `<redacted>`.
    pub fn secret(value: impl Into<String>) -> CmdArg {
        let value = value.into();
        CmdArg {
            secrets: vec![value.clone()],
            value,
            shown: Some(REDACTED.into()),
        }
    }

    /// What the program gets.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// What errors and logs show.
    pub fn shown(&self) -> &str {
        self.shown.as_deref().unwrap_or(&self.value)
    }

    /// The secret values in it (for the diagnostics bundle's scrubbing).
    pub fn secrets(&self) -> &[String] {
        &self.secrets
    }
}

/// Debug output (a log line, a panic message) shows what errors show, never a secret.
impl fmt::Debug for CmdArg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.shown())
    }
}

/// Plain arguments, for commands that carry no secret.
pub fn plain(args: &[&str]) -> Vec<CmdArg> {
    args.iter().map(|a| CmdArg::plain(*a)).collect()
}

/// The arguments as errors show them.
pub fn shown(args: &[CmdArg]) -> String {
    args.iter().map(CmdArg::shown).collect::<Vec<_>>().join(" ")
}

/// The error text of a failed command, `<cmd> <args>: <what it printed>`, with secret
/// arguments shown as `<redacted>` and their values taken out of the output too.
pub fn failure_message(cmd: &str, args: &[CmdArg], output: &str) -> String {
    let mut out = output.trim().to_string();
    let mut secrets: Vec<&str> = args
        .iter()
        .flat_map(|a| a.secrets.iter().map(String::as_str))
        .collect();
    // Longest first, so a secret inside another one doesn't leave part of the longer
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for s in secrets {
        out = remove_secret(&out, s, REDACTED);
    }
    format!("{cmd} {}: {out}", shown(args))
}

/// Shorter secrets than this are removed from text only where they stand as a whole word:
/// as a part of other words, 1 to 3 characters would match almost anywhere.
pub const WHOLE_WORD_BELOW: usize = 4;

/// `text` with every `secret` replaced by `with`: anywhere when it has
/// [`WHOLE_WORD_BELOW`] characters or more, else only as a whole word.
pub fn remove_secret(text: &str, secret: &str, with: &str) -> String {
    if secret.is_empty() || !text.contains(secret) {
        return text.to_string();
    }
    if secret.chars().count() >= WHOLE_WORD_BELOW {
        return text.replace(secret, with);
    }
    let edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
    let mut out = String::with_capacity(text.len());
    let (mut last, mut from) = (0, 0);
    while let Some(i) = text[from..].find(secret) {
        let start = from + i;
        let end = start + secret.len();
        if edge(text[..start].chars().next_back()) && edge(text[end..].chars().next()) {
            out.push_str(&text[last..start]);
            out.push_str(with);
            last = end;
        }
        from = end;
    }
    out.push_str(&text[last..]);
    out
}

/// Words that make an option or variable name secret when they are a whole part of it
/// (`--api-key`, `ACCESS_KEY`, `-auth`), so `--keyboard` and `--passes` are not.
const SECRET_PARTS: &[&str] = &[
    "pass",
    "passwd",
    "password",
    "passphrase",
    "passcode",
    "pwd",
    "pw",
    "pin",
    "otp",
    "authkey",
    "secret",
    "token",
    "key",
    "apikey",
    "auth",
    "authorization",
    "bearer",
    "cookie",
    "session",
    "sessionid",
    "credential",
    "credentials",
    "creds",
    "pkey",
    "private",
    "privatekey",
    "signature",
];

/// Longer words that make a name secret anywhere in it (`DBPASSWORD`, `x-auth-token`).
const SECRET_WORDS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "secret",
    "token",
    "apikey",
    "privatekey",
    "credential",
    "authorization",
    "cookie",
    "bearer",
];

/// Whether an option or variable name says its value is secret: `--password`, `--pass`,
/// `--pw`, `--pin`, `--api-key`, `--access-key`, `--auth`, `--bearer`, `+rcon_password`,
/// `API_KEY`, `Authorization:`, and `-p`/`-P` (a password for mysql, sshpass and others; a
/// port elsewhere, hidden all the same). For log lines (best effort, see
/// `diagnostics::scrub_secret_patterns`) and environment variable names; settings use the
/// narrower [`is_secret_setting`], which must still show `session_connect_cmd`.
pub fn is_secret_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed == "-p" || trimmed == "-P" {
        return true;
    }
    let n = trimmed
        .trim_start_matches(['-', '+', '/'])
        .trim_end_matches([':', '='])
        .to_ascii_lowercase()
        .replace(['-', '.'], "_");
    n.split('_').any(|part| SECRET_PARTS.contains(&part))
        || SECRET_WORDS.iter().any(|w| n.contains(w))
}

/// Whether a setting's name (the Host's and the engine's configuration) says its value is
/// secret: password, token, secret, private key, credentials, API key.
pub fn is_secret_setting(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "secret",
        "token",
        "pkey",
        "private",
        "credential",
        "apikey",
        "api_key",
    ]
    .iter()
    .any(|w| n.contains(w))
}

/// Does this word set an environment variable the way a shell does (`NAME=value`)?
pub fn is_env_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(k, _)| {
        let mut c = k.chars();
        c.next()
            .is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
            && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// An app's command that starts with `NAME=value`: Pyrovision Host runs no shell, so the
/// setting belongs in the app's environment.
pub const SETTING_FIRST: &str =
    "The command starts with a setting (NAME=…). Put it in the app's environment instead.";

/// An app's program that isn't in PATH (`label`: [`program_label`]).
pub fn not_found_sentence(label: &str) -> String {
    format!("Couldn't find {label}. Check its command in Pyrovision Host on the PC.")
}

/// [`not_found_sentence`] in Pyrovision Host's own window (Apps › Test).
pub fn not_found_sentence_here(label: &str) -> String {
    format!("Couldn't find {label}. Check its command.")
}

/// An app's program as an error, the desktop or the TV may name it: the base name of the
/// first word that isn't a shell-style `NAME=value` setting, cut at a `=` (what follows
/// one may be a value: `API-KEY=x game`, `--token=x game`). An app's arguments and
/// environment are never shown: no rule can tell which of them are secret.
pub fn program_label(argv: &[String]) -> String {
    let Some(word) = argv.iter().find(|w| !is_env_assignment(w)) else {
        return "the command".into();
    };
    let base = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let base = base.split('=').next().unwrap_or("");
    if base.is_empty() {
        "the command".into()
    } else {
        base.to_string()
    }
}

/// The first line of what a failed app launch printed, without any of its arguments' or
/// environment's values (`values`), for its error.
pub fn launch_reason(printed: &str, values: &[&str]) -> String {
    let mut line = printed
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string();
    let mut values: Vec<&str> = values.iter().copied().filter(|v| !v.is_empty()).collect();
    values.sort_by_key(|v| std::cmp::Reverse(v.len()));
    for v in values {
        line = remove_secret(&line, v, "…");
    }
    line
}

/// `script` in a PowerShell that finds modules only in Windows' own folder (`$PSHOME`): the
/// module path is set before any command is looked up, so a `NetSecurity` or
/// `ScheduledTasks` in the user's Documents is never loaded, and those two are imported by
/// full path. With `-NoProfile`, nothing of the user's runs (consolidation step 4 review).
pub fn clean_powershell(script: &str) -> String {
    format!(
        "$env:PSModulePath = Join-Path $PSHOME 'Modules'
Import-Module -Name (Join-Path $PSHOME 'Modules\\NetSecurity\\NetSecurity.psd1') -ErrorAction SilentlyContinue
Import-Module -Name (Join-Path $PSHOME 'Modules\\ScheduledTasks\\ScheduledTasks.psd1') -ErrorAction SilentlyContinue
{script}"
    )
}

/// A PowerShell script as `-EncodedCommand` takes it: base64 of its UTF-16LE text.
pub fn powershell_encoded(script: &str) -> String {
    let utf16: Vec<u8> = script
        .encode_utf16()
        .flat_map(|c| c.to_le_bytes())
        .collect();
    crate::util::base64(&utf16)
}

/// The environment of every program an elevated run starts, from `windows` (Windows' folder) and
/// HKLM (`hklm`: a string value of a key, unexpanded). The user's own could name a DLL for .NET to
/// load into an elevated PowerShell (`COR_PROFILER_PATH`), or point `%SystemRoot%` and the
/// temporary folder elsewhere. It has what the driver scripts, `Get-WindowsDriver` and `csc.exe`
/// read; `Temp` in Windows' folder is what they get from the installer, too.
pub fn system_env(
    windows: &str,
    hklm: impl Fn(&str, &str) -> Option<String>,
) -> Vec<(&'static str, String)> {
    const FOLDERS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion";
    const PROFILES: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";
    const MACHINE: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
    let drive = windows.split('\\').next().unwrap_or("C:");
    let folder = |key, value, default: &str| {
        hklm(key, value)
            .map(|v| match v.get(..13) {
                Some(d) if d.eq_ignore_ascii_case("%SystemDrive%") => {
                    format!("{drive}{}", &v[13..])
                }
                _ => v,
            })
            .filter(|v| !v.is_empty() && !v.contains('%'))
            .unwrap_or_else(|| format!(r"{drive}\{default}"))
    };
    let programs = folder(FOLDERS, "ProgramFilesDir", "Program Files");
    let programs_x86 = folder(FOLDERS, "ProgramFilesDir (x86)", "Program Files (x86)");
    let common = folder(FOLDERS, "CommonFilesDir", r"Program Files\Common Files");
    let common_x86 = folder(
        FOLDERS,
        "CommonFilesDir (x86)",
        r"Program Files (x86)\Common Files",
    );
    let data = folder(PROFILES, "ProgramData", "ProgramData");
    let arch = hklm(MACHINE, "PROCESSOR_ARCHITECTURE").unwrap_or_else(|| "AMD64".into());
    let temp = format!(r"{windows}\Temp");
    vec![
        ("SystemRoot", windows.to_string()),
        ("windir", windows.to_string()),
        ("SystemDrive", drive.to_string()),
        ("ComSpec", format!(r"{windows}\System32\cmd.exe")),
        ("Path", format!(r"{windows}\System32")),
        ("PATHEXT", ".COM;.EXE;.BAT;.CMD".into()),
        ("TEMP", temp.clone()),
        ("TMP", temp),
        ("PROCESSOR_ARCHITECTURE", arch),
        ("ProgramFiles", programs.clone()),
        ("ProgramW6432", programs),
        ("ProgramFiles(x86)", programs_x86),
        ("CommonProgramFiles", common.clone()),
        ("CommonProgramW6432", common),
        ("CommonProgramFiles(x86)", common_x86),
        ("ProgramData", data.clone()),
        ("ALLUSERSPROFILE", data),
    ]
}

/// What PowerShell runs for `script` in an elevated copy of the Host (`admin.rs`): any
/// error stops it with exit code 1 (a cmdlet's error doesn't stop a script on its own), so
/// a failure isn't lost.
pub fn elevated_script(script: &str) -> String {
    format!(
        "$ErrorActionPreference = 'Stop'\ntry {{\n{script}\n}} catch {{\n[Console]::Error.WriteLine($_)\nexit 1\n}}\nexit 0"
    )
}

/// What an elevated copy runs for a script file of the install folder with `args` (this
/// program's own words): its exit code, or 1 when it throws. The module path is Windows' own,
/// as in [`clean_powershell`].
pub fn script_file(path: &str, args: &[&str]) -> String {
    let args: String = args
        .iter()
        .map(|a| match a.strip_prefix('-') {
            // A parameter's name, which quotes would turn into a value
            Some(name) if name.bytes().all(|b| b.is_ascii_alphanumeric()) => format!(" {a}"),
            _ => format!(" {}", ps_quote(a)),
        })
        .collect();
    elevated_script(&format!(
        "$global:LASTEXITCODE = 0\n& {}{args}\nexit $LASTEXITCODE",
        ps_quote(path)
    ))
}

/// The PowerShell parameters starting with `-P` that the Host's own scripts use
/// (`win_firewall.rs`, `win_engine.rs`, `windows.rs`): the diagnostics'
/// secret scrub keeps these, as whole words in any case, instead of reading them as a
/// password glued to `-p`/`-P` (`-Pcalvin`). A script that uses another one adds it here
/// (a test reads the scripts).
pub const PS_P_PARAMETERS: &[&str] = &[
    "PassThru",
    "PolicyStore",
    "Principal",
    "Profile",
    "Program",
    "Protocol",
];

/// Characters PowerShell takes as a single quote: the ASCII one and the typographic
/// U+2018–U+201B (‘ ’ ‚ ‛). Any of them ends a single-quoted string.
const PS_SINGLE_QUOTES: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];

/// `v` for inside a PowerShell single-quoted string: each single quote (any of
/// [`PS_SINGLE_QUOTES`]) doubled, PowerShell's escape.
pub fn ps_escape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        out.push(c);
        if PS_SINGLE_QUOTES.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// `v` as a PowerShell single-quoted string ([`ps_escape`]).
pub fn ps_quote(v: &str) -> String {
    format!("'{}'", ps_escape(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_elevated_program_gets_windows_own_environment() {
        let env = system_env(r"D:\Windows", |key, value| match value {
            "ProgramFilesDir" => Some(r"E:\Programs".into()),
            "ProgramData" if key.ends_with("ProfileList") => {
                Some(r"%SystemDrive%\ProgramData".into())
            }
            // One it can't expand: the default
            "CommonFilesDir" => Some(r"%ProgramFiles%\Common Files".into()),
            _ => None,
        });
        let get = |name: &str| {
            let mut found = env.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name));
            let value = found.next().map(|(_, v)| v.as_str());
            assert!(found.next().is_none(), "{name} twice");
            value
        };
        for (name, value) in [
            ("SystemRoot", r"D:\Windows"),
            ("windir", r"D:\Windows"),
            ("SystemDrive", "D:"),
            ("TEMP", r"D:\Windows\Temp"),
            ("Path", r"D:\Windows\System32"),
            ("ProgramFiles", r"E:\Programs"),
            ("ProgramFiles(x86)", r"D:\Program Files (x86)"),
            ("CommonProgramFiles", r"D:\Program Files\Common Files"),
            ("ProgramData", r"D:\ProgramData"),
            ("PROCESSOR_ARCHITECTURE", "AMD64"),
        ] {
            assert_eq!(get(name), Some(value), "{name}");
        }
        assert!(!env.iter().any(|(n, _)| n.starts_with("COR")));
    }

    /// `windows.rs` isn't compiled here, so its text is read: Windows' programs start in one
    /// place, which clears the user's environment in an elevated run. So does the drivers' guard.
    #[test]
    fn windows_programs_start_in_one_place() {
        let source = include_str!("windows.rs");
        let start = "Command::new(system_program(";
        assert_eq!(source.matches(start).count(), 1);
        let body = |from: &str, end: &str| {
            let after = &source[source.find(from).unwrap()..];
            &after[..after.find(end).unwrap()]
        };
        assert!(body(start, "\n}").contains("clean(&mut c);"));
        assert!(body("fn guard(&self)", "\n    }").contains("clean(&mut c);"));
        let body = body("fn clean(", "\n}");
        assert!(body.contains("if elevated()"), "{body}");
        assert!(body.contains(".env_clear()"), "{body}");
        assert!(body.contains("system_env("), "{body}");
    }

    #[test]
    fn a_script_file_keeps_its_exit_code() {
        let s = script_file(
            r"C:\Program Files\It's\install.ps1",
            &["-Names", "A,B", "-Uninstall"],
        );
        assert!(
            s.contains("& 'C:\\Program Files\\It''s\\install.ps1' -Names 'A,B' -Uninstall\n"),
            "{s}"
        );
        assert!(s.contains("exit $LASTEXITCODE\n} catch"), "{s}");
        // Never a bare word with anything else in it
        assert!(script_file("x", &["-a;b"]).contains("& 'x' '-a;b'"));
    }
}
