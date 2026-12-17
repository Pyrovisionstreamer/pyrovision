//! Command errors never carry a secret: an app's environment values and secret-looking
//! options. The failing program here is a script that prints every
//! argument back, the worst case. Every value is made up.

use pyrovision_host_core::diagnostics::{base64_needles, scrub_secrets};
use pyrovision_host_core::platform::command::{
    elevated_script, powershell_encoded, ps_escape, ps_quote, CmdArg, REDACTED,
};
use pyrovision_host_core::util::base64;

const PASSWORD: &str = "Zq7-made-up-Pw4x'9";

/// Every form of `secret` an error must not hold: as it is, and in base64 (UTF-8 and the
/// UTF-16LE an encoded PowerShell script uses), whole or inside a longer stream.
fn forms(secret: &str) -> Vec<String> {
    let utf16: Vec<u8> = secret
        .encode_utf16()
        .flat_map(|c| c.to_le_bytes())
        .collect();
    let mut f = vec![
        secret.to_string(),
        base64(secret.as_bytes()),
        base64(&utf16),
    ];
    f.extend(base64_needles(secret.as_bytes()));
    f.extend(base64_needles(&utf16));
    f
}

fn assert_clean(text: &str, secret: &str) {
    for f in forms(secret) {
        assert!(!text.contains(&f), "{f:?} in {text:?}");
    }
}

#[test]
fn the_debug_and_shown_forms_hide_a_secret() {
    let a = CmdArg::secret(PASSWORD);
    assert_eq!(a.value(), PASSWORD);
    assert_eq!(a.shown(), REDACTED);
    assert_eq!(format!("{a:?}"), format!("{REDACTED:?}"));
    let args = [CmdArg::plain("--token"), a];
    assert_clean(&format!("{args:?}"), PASSWORD);
}

/// What the elevated copy runs stops at the first error with exit code 1.
#[test]
fn an_elevated_script_stops_at_an_error() {
    assert!(elevated_script("x").starts_with("$ErrorActionPreference = 'Stop'\n"));
    assert!(elevated_script("x").ends_with("exit 1\n}\nexit 0"));
}

/// PowerShell ends a single-quoted string at the typographic quotes U+2018–U+201B too, so
/// they are doubled like `'`.
#[test]
fn powershell_quoting_doubles_every_kind_of_single_quote() {
    assert_eq!(
        ps_escape("a'b\u{2018}c\u{2019}d\u{201A}e\u{201B}f\"g"),
        "a''b\u{2018}\u{2018}c\u{2019}\u{2019}d\u{201A}\u{201A}e\u{201B}\u{201B}f\"g"
    );
    assert_eq!(ps_quote("Jo’s"), "'Jo’’s'");
}

/// A failing program that prints its arguments to stderr, in the target's temp dir.
#[cfg(unix)]
fn echo_and_fail() -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "fake-program-{}",
        pyrovision_host_core::store::random_uuid()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("pyrovision-engine");
    std::fs::write(
        &script,
        "#!/bin/sh\n[ \"$1\" = noop ] && exit 0\necho \"bad arguments: $*\" >&2\nexit 3\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A child another test thread forked meanwhile may hold the new file open until it
    // execs (ETXTBSY): wait until the script runs
    for _ in 0..200 {
        match std::process::Command::new(&script).arg("noop").status() {
            Err(e) if e.raw_os_error() == Some(26) => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            _ => break,
        }
    }
    script
}

#[cfg(target_os = "linux")]
#[test]
fn a_failing_command_on_linux_has_no_secret_in_its_error() {
    use pyrovision_host_core::platform::linux::run_args;
    let fake = echo_and_fail();
    let args = [
        CmdArg::plain("/etc/pv/app.conf"),
        CmdArg::plain("--token"),
        CmdArg::secret(PASSWORD),
    ];
    let err = run_args(fake.to_str().unwrap(), &args).unwrap_err();
    assert!(
        err.message
            .contains("/etc/pv/app.conf --token <redacted>: bad arguments: "),
        "{}",
        err.message
    );
    // The program printed the secret back; the error doesn't
    assert_clean(&err.message, PASSWORD);
}

/// An app whose systemd-run fails: the error (the journal, the window, the TV) names the
/// program and says why, and holds none of its arguments or environment, whatever they
/// look like. The failing program prints every argument back, the worst case.
#[cfg(target_os = "linux")]
#[test]
fn an_apps_launch_error_holds_none_of_its_arguments_or_environment() {
    use pyrovision_host_core::platform::linux::run_systemd_run;
    use pyrovision_host_core::platform::LaunchSpec;
    let fake = echo_and_fail();
    let argv = [
        "game",
        "--remember-password",
        "--password",
        "hunter2xyz",
        "-pGlued42",
        "steam-login-name",
        "plainpass99",
        "https://u:pw-url-77@example.invalid/x",
        "-v",
    ];
    let mut spec = LaunchSpec {
        name: "Game".into(),
        argv: argv.iter().map(|s| s.to_string()).collect(),
        working_dir: Some("/home/someone/games".into()),
        env: Default::default(),
    };
    spec.env
        .insert("STEAM_TOKEN".into(), "env-made-up-000".into());
    spec.env.insert("MODE".into(), "unnamed-secret-11".into());
    let err = run_systemd_run(
        fake.to_str().unwrap(),
        &spec,
        "app-pyrovision-game-000001.service",
        "/usr/bin/game",
    )
    .unwrap_err();
    // The sentence names the program; why is the detail (the log)
    assert_eq!(err.message, "game didn't start.");
    let detail = err.detail.clone().unwrap_or_default();
    assert!(
        detail.starts_with("systemd-run exit status: 3: bad arguments: "),
        "{detail}"
    );
    for v in argv[1..]
        .iter()
        .chain(&["env-made-up-000", "unnamed-secret-11", "/home/someone"])
    {
        assert!(!err.full().contains(v), "{v} in {}", err.full());
    }
}

#[test]
fn errors_name_an_apps_program_only() {
    use pyrovision_host_core::platform::command::{launch_reason, program_label};
    let label =
        |argv: &[&str]| program_label(&argv.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(label(&["/usr/bin/game", "--password", "x"]), "game");
    assert_eq!(
        label(&["API_KEY=x", "FOO=y", "/opt/x/run.sh", "-v"]),
        "run.sh"
    );
    assert_eq!(label(&[r"C:\Games\x.exe", "--token", "y"]), "x.exe");
    assert_eq!(label(&["API_KEY=only-a-setting"]), "the command");
    assert_eq!(label(&[]), "the command");
    // A first word with `=` that isn't a setting: cut at the `=`, never its value
    assert_eq!(label(&["API-KEY=sk-live-123", "game"]), "API-KEY");
    assert_eq!(label(&["--token=sk-live-123", "game"]), "--token");
    assert_eq!(label(&["/opt/=sk-live-123", "game"]), "the command");
    // The first line printed, the values taken out (short ones as whole words)
    assert_eq!(
        launch_reason(
            "\nFailed: unknown option --password hunter2xyz -v\nmore\n",
            &["--password", "hunter2xyz", "-v"]
        ),
        "Failed: unknown option … … …"
    );
}

#[test]
fn the_bundle_scrubber_finds_a_secret_inside_base64() {
    // An encoded PowerShell script holding it, and its plain base64, in a log
    let script = format!("& 'x.exe' --token '{PASSWORD}'");
    let log = format!(
        "ran powershell -EncodedCommand {} and {} and {}",
        powershell_encoded(&script),
        base64(PASSWORD.as_bytes()),
        base64(format!("ab{PASSWORD}").as_bytes())
    );
    let out = scrub_secrets(&log, &[PASSWORD.to_string()]);
    assert_clean(&out, PASSWORD);
    assert!(out.contains("<secret-removed>"));
    // Needles shorter than MIN_NEEDLE would remove too much, so there are none
    assert!(base64_needles(b"ab").is_empty());
    assert!(!base64_needles(b"abcd").is_empty());
}

#[test]
fn secret_option_names() {
    use pyrovision_host_core::platform::command::{is_secret_name, is_secret_setting};
    // The reviewer's examples, and a few more
    for name in [
        "--api-key",
        "--apikey",
        "API_KEY",
        "--pass",
        "--passphrase",
        "-p",
        "--key",
        "--access-key",
        "--auth",
        "--bearer",
        "Authorization:",
        "+password",
        "+rcon_password",
        "--session-id",
        "--cookie",
        "DB_PASSWORD",
        "--client-secret",
    ] {
        assert!(is_secret_name(name), "{name}");
    }
    for name in [
        "--pw",
        "--pin",
        "--passcode",
        "--otp",
        "--authkey",
        "-P",
        "/password",
    ] {
        assert!(is_secret_name(name), "{name}");
    }
    for name in [
        "--keyboard",
        "--passes",
        "--monkey",
        "--port",
        "--fullscreen",
        "--no-sandbox",
        "--spinner",
    ] {
        assert!(!is_secret_name(name), "{name}");
    }
    // Settings keep the narrow rule: the engine config must still show these
    for key in [
        "session_connect_cmd",
        "key_repeat_delay",
        "key_rightalt_to_key_win",
    ] {
        assert!(!is_secret_setting(key), "{key}");
    }
    assert!(is_secret_setting("credentials_file"));
}

#[test]
fn the_bundle_shows_an_apps_command_as_its_program_and_a_count() {
    use pyrovision_host_core::diagnostics::app_command_summary;
    assert_eq!(
        app_command_summary("game --remember-password --password hunter2xyz"),
        "game (3 arguments hidden)"
    );
    assert_eq!(
        app_command_summary(r#"/usr/bin/game --password "correct horse battery staple""#),
        "game (2 arguments hidden)"
    );
    assert_eq!(
        app_command_summary("API_KEY=sk-live-123456 game"),
        "game (1 argument hidden)"
    );
    assert_eq!(app_command_summary("steam"), "steam");
    assert_eq!(
        app_command_summary("API-KEY=sk-live-123 game"),
        "API-KEY (1 argument hidden)"
    );
    assert_eq!(
        app_command_summary("--token=sk-live-123 game"),
        "--token (1 argument hidden)"
    );
    assert_eq!(
        app_command_summary(r#"game --password "unclosed secret"#),
        "(the command could not be read)"
    );
}

/// The Linux launcher with an environment setting where the program goes: the PATH lookup
/// fails before anything runs, and its error (the journal, the window, the TV) names the
/// setting, not its value.
#[cfg(target_os = "linux")]
#[test]
fn a_launch_of_a_setting_instead_of_a_program_doesnt_show_its_value() {
    use pyrovision_host_core::platform::LaunchSpec;
    let spec = LaunchSpec {
        name: "Game".into(),
        argv: vec!["API_KEY=sk-made-up-246".into(), "game".into()],
        working_dir: None,
        env: Default::default(),
    };
    let launcher = pyrovision_host_core::platform::linux::platform().launcher;
    let err = launcher.spawn(&spec).unwrap_err();
    assert!(!err.message.contains("sk-made-up-246"), "{}", err.message);
    assert_eq!(
        err.message,
        "The command starts with a setting (NAME=…). Put it in the app's environment instead."
    );
    // A program that isn't there: named, its arguments not
    let spec = LaunchSpec {
        argv: vec![
            "no-such-program-pv-test".into(),
            "--password".into(),
            "hunter2xyz".into(),
        ],
        ..spec
    };
    let err = launcher.spawn(&spec).unwrap_err();
    assert_eq!(
        err.message,
        "Couldn't find no-such-program-pv-test. Check its command in Pyrovision Host on the PC."
    );
    // A first word with a `=` that isn't a setting: named up to the `=`
    for (first, want) in [
        (
            "API-KEY=sk-made-up-246",
            "Couldn't find API-KEY. Check its command in Pyrovision Host on the PC.",
        ),
        (
            "--token=sk-made-up-246",
            "Couldn't find --token. Check its command in Pyrovision Host on the PC.",
        ),
    ] {
        let spec = LaunchSpec {
            argv: vec![first.into(), "game".into()],
            ..spec.clone()
        };
        let err = launcher.spawn(&spec).unwrap_err();
        assert_eq!(err.message, want);
    }
}
