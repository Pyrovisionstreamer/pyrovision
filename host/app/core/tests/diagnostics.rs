//! `pyrovision-host --diagnostics`: what the bundle holds, that secrets never get in
//! (redacted or not), that personal details are removed on request, and the prompt.
//! Every identifier here is made up.

mod common;

use common::*;
use pyrovision_host_core::diagnostics::{
    finish_file, hide_secret_values, iwd_network_name, parse_args, parse_nmcli_wifi, run,
    sanitize_host_config, scrub_secrets, serial_of_display_id, CliArgs, Personal, Redactor,
};
use pyrovision_host_core::model::{AppEntry, Monitor};
use pyrovision_host_core::store::{DisplaySettings, Store};
use pyrovision_host_core::util::sha256_hex;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const USER_NAME: &str = "tester-jane";
const FULL_NAME: &str = "Jane Tester";
const COMPUTER: &str = "testbox-77";
const SERIAL_1: &str = "SN-TEST-0001";
const SERIAL_2: &str = "SN-TEST-0002";
const LAN_IP: &str = "10.20.30.40";
const PUBLIC_IP: &str = "203.0.113.9";
const MAC: &str = "0a:1b:2c:3d:4e:5f";
const WIFI: &str = "Test Wifi Net";
const KEY_BLOCK: &str = "-----BEGIN PRIVATE KEY-----\nTUFERSBVUCBLRVk=\n-----END PRIVATE KEY-----";

fn temp(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-diag-{name}-{}",
        pyrovision_host_core::store::random_uuid()
    ))
}

/// Every file of a bundle folder, by its path inside it.
fn read_bundle(dir: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, d: &Path, out: &mut BTreeMap<String, String>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                // `crash/…` as in the bundle, whatever the OS's separator
                let rel = p
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, std::fs::read_to_string(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// The bundle's files and what the command printed, to check them all alike.
fn with_stdout(files: &BTreeMap<String, String>, out: &str) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = files.clone().into_iter().collect();
    all.push(("stdout".into(), out.to_string()));
    all
}

/// A Host whose engine, settings and state hold made-up secrets and personal details.
async fn planted() -> (Harness, String, Personal) {
    let h = Harness::new().await;
    let token = h.pair("tv-1").await;
    {
        let mut f = h.fake.state.lock().unwrap();
        f.monitors = vec![Monitor {
            connector: "DP-1".into(),
            make: "Test Make".into(),
            model: "Test Model".into(),
            serial: SERIAL_1.into(),
            width: 2560,
            height: 1440,
            refresh: 60.0,
            ..Default::default()
        }];
    }
    let engine_log = format!(
        "[x]: Info: client {LAN_IP} connected from {MAC} via {PUBLIC_IP}:47989\n\
         [x]: Info: home /home/{USER_NAME}/.config on {COMPUTER}.local, wifi {WIFI}\n\
         [x]: Info: monitor Test Make Test Model {SERIAL_1}\n\
         [x]: Debug: oops, logged the login {KEY}\n\
         {KEY_BLOCK}\n\
         [x]: Info: link-local fe80::1234:5678:9abc:def0%eth0, loopback 127.0.0.1 ::1\n"
    );
    {
        // The engine's journal (read first) and its API log (the fallback) say the same
        let mut f = h.fake.state.lock().unwrap();
        f.engine_log = Some(engine_log.clone());
        f.host_log = Some(host_journal(&token));
    }
    {
        let mut e = h.engine.state.lock().unwrap();
        e.log = engine_log;
        e.config.insert(
            "session_connect_cmd".into(),
            json!("/usr/share/pyrovision-engine/pyrovision-stream start"),
        );
        e.config
            .insert("webhook_token".into(), json!("tok-SECRET-123"));
        e.config.insert(
            "pkey".into(),
            json!(format!("/home/{USER_NAME}/.config/x/key.pem")),
        );
        e.config
            .insert("password_hint".into(), json!("hunter2-secret"));
    }
    h.host
        .store()
        .update(|c| {
            c.host_name = COMPUTER.into();
            c.displays.insert(
                format!("edid:Test Make:Test Model:{SERIAL_2}"),
                DisplaySettings::default(),
            );
            let mut app = AppEntry::new(
                "Game",
                r#"game --token tok-ARG-555 --password "correct horse battery staple" --fullscreen"#,
            );
            app.env.insert("API_KEY".into(), "app-secret-999".into());
            c.apps.push(app);
        })
        .unwrap();
    // A session line and a crash file with personal details in them
    std::fs::create_dir_all(&h.state_dir).unwrap();
    std::fs::write(
        h.state_dir.join("sessions.jsonl"),
        format!("{{\"client\": \"{FULL_NAME}'s TV\", \"outcome\": \"client\"}}\n"),
    )
    .unwrap();
    pyrovision_host_core::crash::write_crash(
        &pyrovision_host_core::crash::crash_dir(&h.state_dir),
        1_800_000_000,
        &format!("panicked at /home/{USER_NAME}/src/main.rs:1:1\n"),
    )
    .unwrap();

    let mut personal = Personal::discover(&h.host).await;
    // What the OS would add on a real PC (the fake platform reads none of it)
    personal.user_names.extend([
        USER_NAME.to_string(),
        FULL_NAME.to_string(),
        "Jane".to_string(),
        "Tester".to_string(),
    ]);
    personal.wifi_names.push(WIFI.into());
    (h, token, personal)
}

/// The Host's journal as it could read before command errors hid secrets: an app's
/// failed `systemd-run` (environment values, a token, a quoted password), the plaintext
/// link token in a header, a Windows encoded script, the engine's key in a URL, and a private key whose BEGIN line the journal's line limit cut off. None of the
/// app values here are in the app's current settings: only their form gives them away.
fn host_journal(token: &str) -> String {
    let script = format!("& 'x.exe' --token '{KEY}'");
    let encoded = pyrovision_host_core::platform::command::powershell_encoded(&script);
    let p = |t: &str| format!("2026-10-25T10:00:00+0000 {COMPUTER} pyrovision-host[42]: {t}\n");
    [
        p("pyrovision: Pyrovision Host 0.1.0 (abcdef123456)"),
        p(
            "pyrovision: couldn't start Old: systemd-run --user --unit=app-old.service \
           --setenv=OLD_TOKEN=old-env-value-321 with space --setenv=LANG=C -- /usr/bin/old \
           --token old-arg-654 --api-key=old-key-987 --password \"old quoted pass\" -v: Failed",
        ),
        p(&format!(
            "pyrovision: link request Authorization: Bearer {token}"
        )),
        p(&format!(
            "powershell -NoProfile -Command Start-Process powershell -ArgumentList \
             '-NoProfile','-EncodedCommand','{encoded}': failed"
        )),
        p(&format!("curl https://pv-user:{KEY}@127.0.0.1:47990/api")),
        p("MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw"),
        p("ORPHANKEYBODYLINEtwoORPHANKEYBODY2"),
        p("-----END PRIVATE KEY-----"),
        p("pyrovision: stream started"),
    ]
    .concat()
}

fn secrets_of(token: &str) -> Vec<String> {
    let script = format!("& 'x.exe' --token '{KEY}'");
    vec![
        KEY.to_string(),
        token.to_string(),
        sha256_hex(token.as_bytes()),
        "BEGIN PRIVATE KEY".to_string(),
        "TUFERSBVUCBLRVk=".to_string(),
        "tok-SECRET-123".to_string(),
        "hunter2-secret".to_string(),
        "app-secret-999".to_string(),
        "tok-ARG-555".to_string(),
        "correct horse".to_string(),
        "battery staple".to_string(),
        "old-env-value-321".to_string(),
        "with space".to_string(),
        "old-arg-654".to_string(),
        "old-key-987".to_string(),
        "old quoted".to_string(),
        "quoted pass".to_string(),
        pyrovision_host_core::platform::command::powershell_encoded(&script),
        pyrovision_host_core::util::base64(KEY.as_bytes()),
        "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw".to_string(),
        "ORPHANKEYBODYLINEtwo".to_string(),
    ]
}

/// Every JSON file still parses, and every line of a JSON-lines file.
fn assert_valid_json(files: &BTreeMap<String, String>) {
    for (name, text) in files {
        if name.ends_with(".json") {
            serde_json::from_str::<Value>(text).unwrap_or_else(|e| panic!("{name}: {e}\n{text}"));
        }
        if name.ends_with(".jsonl") {
            for line in text.lines() {
                serde_json::from_str::<Value>(line)
                    .unwrap_or_else(|e| panic!("{name}: {e}\n{line}"));
            }
        }
    }
}

const PERSONAL_VALUES: &[&str] = &[
    "Living room Fire TV",
    USER_NAME,
    FULL_NAME,
    COMPUTER,
    SERIAL_1,
    SERIAL_2,
    LAN_IP,
    PUBLIC_IP,
    MAC,
    WIFI,
    "fe80::1234",
];

async fn bundle(h: &Harness, personal: &Personal, redact: Option<bool>) -> (PathBuf, String) {
    let args = CliArgs {
        dir: temp("out"),
        redact,
    };
    let mut out = Vec::new();
    let dir = run(&h.host, &args, personal, false, &mut out, &mut &b""[..])
        .await
        .unwrap();
    (dir, String::from_utf8(out).unwrap())
}

#[tokio::test]
async fn secrets_are_never_in_the_bundle_redacted_or_not() {
    let (h, token, personal) = planted().await;
    let hash = sha256_hex(token.as_bytes());
    assert!(
        h.host.store().read(|c| c.devices[0].token_sha256 == hash),
        "the harness stores the token's hash"
    );
    for redact in [Some(true), Some(false)] {
        let (dir, out) = bundle(&h, &personal, redact).await;
        let files = read_bundle(&dir);
        for (name, text) in with_stdout(&files, &out) {
            for s in secrets_of(&token) {
                assert!(!text.contains(&s), "{redact:?}: {name} holds {s:?}");
            }
        }
        // The engine log still says what happened around the scrubbed parts
        let log = &files["engine.log"];
        assert!(log.contains("<secret-removed>"), "{log}");
        assert!(log.contains("<private key removed>"), "{log}");
        assert_valid_json(&files);
        let cfg: Value = serde_json::from_str(&files["engine-config.json"]).unwrap();
        assert_eq!(cfg["webhook_token"], "<hidden>");
        assert_eq!(cfg["capture"], "wlr");
        // The wide rule for command lines doesn't hide useful settings
        assert_eq!(
            cfg["session_connect_cmd"],
            "/usr/share/pyrovision-engine/pyrovision-stream start"
        );
        // What the logs still say around the removed parts
        let host_log = &files["host.log"];
        assert!(
            host_log.contains("couldn't start Old: systemd-run <old launch command removed>\n"),
            "{host_log}"
        );
        assert!(
            host_log.contains("Authorization: <secret-removed>"),
            "{host_log}"
        );
        assert!(
            host_log.contains("'-EncodedCommand','<secret-removed>'"),
            "{host_log}"
        );
        assert!(host_log.contains("<private key removed>"), "{host_log}");
        assert!(
            host_log.contains("pyrovision: stream started"),
            "{host_log}"
        );
        let host: Value = serde_json::from_str(&files["host-config.json"]).unwrap();
        assert!(host["devices"][0].get("token_sha256").is_none());
        assert_eq!(host["devices"][0]["device_id"], "tv-1");
        assert_eq!(host["apps"][0]["env"]["API_KEY"], "<hidden>");
        assert_eq!(host["apps"][0]["command"], "game (5 arguments hidden)");
    }
}

#[tokio::test]
async fn personal_details_are_removed_on_request_and_make_and_model_stay() {
    let (h, _token, personal) = planted().await;
    let (dir, out) = bundle(&h, &personal, Some(true)).await;
    let files = read_bundle(&dir);
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    for want in [
        "README.txt",
        "summary.json",
        "status.json",
        "health.json",
        "system.json",
        "host-config.json",
        "engine-config.json",
        "engine.log",
        "host.log",
        "sessions.jsonl",
    ] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }
    assert!(
        names.iter().any(|n| n.starts_with("crash/crash-")),
        "{names:?}"
    );
    for (name, text) in with_stdout(&files, &out) {
        let low = text.to_lowercase();
        for v in PERSONAL_VALUES {
            assert!(
                !low.contains(&v.to_lowercase()),
                "{name} holds {v:?}:\n{text}"
            );
        }
    }
    let log = &files["engine.log"];
    assert!(
        log.contains("client <lan-ip-1> connected from <mac-1> via <ip-1>:47989"),
        "{log}"
    );
    assert!(log.contains("/home/<user-"), "{log}");
    assert!(log.contains("<computer-1>.local"), "{log}");
    assert!(log.contains("wifi <wifi-1>"), "{log}");
    assert!(log.contains("link-local <lan-ip6-1>%eth0"), "{log}");
    // Loopback addresses aren't personal
    assert!(log.contains("loopback 127.0.0.1 ::1"), "{log}");
    // Make and model stay, the serial goes; the same serial gets the same placeholder
    assert!(
        log.contains("monitor Test Make Test Model <serial-"),
        "{log}"
    );
    let system: Value = serde_json::from_str(&files["system.json"]).unwrap();
    assert_eq!(system["monitors"][0]["make"], "Test Make");
    assert_eq!(system["monitors"][0]["model"], "Test Model");
    let s1 = system["monitors"][0]["serial"].as_str().unwrap();
    assert!(s1.starts_with("<serial-"));
    assert!(log.contains(&format!("Test Model {s1}")));
    let host: Value = serde_json::from_str(&files["host-config.json"]).unwrap();
    assert!(host["displays"]
        .as_object()
        .unwrap()
        .keys()
        .any(|k| k.starts_with("edid:Test Make:Test Model:<serial-")));
    // The client name a user chose (here with their name in it) goes whole
    assert!(
        files["sessions.jsonl"].contains("<device-"),
        "{}",
        files["sessions.jsonl"]
    );
    let host: Value = serde_json::from_str(&files["host-config.json"]).unwrap();
    assert!(host["devices"][0]["device_name"]
        .as_str()
        .unwrap()
        .starts_with("<device-"));
    assert_valid_json(&files);
    // The README says what was done, by kind and count only
    let readme = &files["README.txt"];
    assert!(readme.contains("sent nothing anywhere"), "{readme}");
    assert!(readme.contains("Personal details removed"), "{readme}");
    assert!(readme.contains("IP addresses: 3 different"), "{readme}");
    assert!(readme.contains("engine.log ("), "{readme}");
    assert!(out.contains("IP addresses: 3 different"), "{out}");
    assert!(out.contains("personal details removed"), "{out}");
    // The folder is the user's own
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
    assert!(dir
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("pyrovision-diagnostics-"));
}

#[tokio::test]
async fn without_redaction_the_details_stay_and_the_readme_says_so() {
    let (h, _token, personal) = planted().await;
    let (dir, out) = bundle(&h, &personal, Some(false)).await;
    let files = read_bundle(&dir);
    assert!(files["engine.log"].contains(LAN_IP));
    assert!(files["host-config.json"].contains(COMPUTER));
    assert!(files["README.txt"].contains("were NOT removed"));
    assert!(out.contains("NOT removed"));
    // The listing printed counts, never the values
    for v in PERSONAL_VALUES {
        assert!(
            !out.to_lowercase().contains(&v.to_lowercase()),
            "{v}: {out}"
        );
    }
}

#[tokio::test]
async fn the_prompt_decides_only_without_a_flag() {
    let (h, _token, personal) = planted().await;
    let ask = |answer: &'static str, redact: Option<bool>, interactive: bool| {
        let h = &h;
        let personal = &personal;
        async move {
            let args = CliArgs {
                dir: temp("prompt"),
                redact,
            };
            let mut out = Vec::new();
            let dir = run(
                &h.host,
                &args,
                personal,
                interactive,
                &mut out,
                &mut answer.as_bytes(),
            )
            .await
            .unwrap();
            let readme = std::fs::read_to_string(dir.join("README.txt")).unwrap();
            (
                readme.contains("Personal details removed"),
                String::from_utf8(out).unwrap(),
            )
        }
    };
    let (removed, out) = ask("n\n", None, true).await;
    assert!(!removed);
    assert!(out.contains("Remove them from the bundle? [Y/n]"));
    assert!(ask("\n", None, true).await.0, "Enter means yes");
    assert!(ask("y\n", None, true).await.0);
    // Not on a terminal (how Claude Code runs it): removed, nothing asked
    let (removed, out) = ask("n\n", None, false).await;
    assert!(removed);
    assert!(!out.contains("[Y/n]"));
    // A flag wins over the answer
    assert!(!ask("y\n", Some(false), true).await.0);
}

#[tokio::test]
async fn two_bundles_never_overwrite_each_other() {
    let (h, _token, personal) = planted().await;
    let parent = temp("twice");
    let args = CliArgs {
        dir: parent.clone(),
        redact: Some(true),
    };
    let mut out = Vec::new();
    let a = run(&h.host, &args, &personal, false, &mut out, &mut &b""[..])
        .await
        .unwrap();
    let b = run(&h.host, &args, &personal, false, &mut out, &mut &b""[..])
        .await
        .unwrap();
    assert_ne!(a, b);
    assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 2);
}

#[test]
fn reading_the_settings_never_writes_them() {
    let dir = temp("store");
    let path = dir.join("host.json");
    let s = Store::open_read_only(&path).unwrap();
    s.update(|c| c.host_name = "x".into()).unwrap();
    assert!(!path.exists() && !dir.exists());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&path, r#"{"host_id": "id-1", "host_name": "kept"}"#).unwrap();
    let s = Store::open_read_only(&path).unwrap();
    assert_eq!(s.read(|c| c.host_name.clone()), "kept");
    s.update(|c| c.host_name = "changed".into()).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains("kept"));
    std::fs::write(&path, "not json").unwrap();
    assert!(Store::open_read_only(&path).is_err());
}

#[test]
fn redaction_finds_addresses_by_their_form_only() {
    let mut r = Redactor::new(&Personal::default());
    let keep = [
        "version 2026.914.233613-pyrovision.1 and 2:0.1.0.e8-1",
        "at 23:14:05.123 on 2026-10-25T23:14:05Z",
        "uuid a1b2c3d4-0000-4000-8000-00000000e001",
        "rust pyrovision_host_core::host and std::string",
        "loopback 127.0.0.1, any 0.0.0.0, mask 255.255.255.0, ::1 and ::",
        "five parts 1.2.3.4.5, no mac 00:00:00:00:00:00",
    ];
    for k in keep {
        assert_eq!(r.redact(k), k);
    }
    assert_eq!(
        r.redact("lan 192.168.7.23:47989, cgnat 100.64.1.2, link 169.254.0.9."),
        "lan <lan-ip-1>:47989, cgnat <lan-ip-2>, link <lan-ip-3>."
    );
    // The same value keeps its number, in this text or a later one
    assert_eq!(r.redact("again 192.168.7.23"), "again <lan-ip-1>");
    assert_eq!(r.redact("subnet 192.168.7.0/24"), "subnet <lan-ip-4>/24");
    assert_eq!(r.redact("public 198.51.100.7"), "public <ip-1>");
    assert_eq!(
        r.redact("mac AA:BB:CC:DD:EE:01 and aa-bb-cc-dd-ee-01, ip_10.1.2.3"),
        "mac <mac-1> and <mac-1>, ip_<lan-ip-5>"
    );
    assert_eq!(
        r.redact("v6 2001:db8::7 [fd00::5]:47989 fe80::1:"),
        "v6 <ip6-1> [<lan-ip6-1>]:47989 <lan-ip6-2>:"
    );
    // 5 LAN and 1 public IPv4, 1 public and 2 local IPv6
    assert_eq!(r.summary()["IP addresses"], 9);
    assert_eq!(r.summary()["MAC addresses"], 1);
}

#[test]
fn redaction_of_names_is_whole_word_and_case_blind() {
    let p = Personal {
        user_names: vec![
            "jdoe".into(),
            "pyrovision".into(),
            "al".into(),
            "1000".into(),
        ],
        computer_names: vec!["DeskBox".into(), "localhost".into()],
        serials: vec!["SN-TEST-0009".into()],
        wifi_names: vec!["Cafe Net".into()],
        device_names: Vec::new(),
    };
    let mut r = Redactor::new(&p);
    assert_eq!(
        r.redact("/home/jdoe/x JDOE jdoe_bak jdoes deskbox.local DESKBOX sn-test-0009 cafe net"),
        "/home/<user-1>/x <user-1> <user-1>_bak jdoes <computer-1>.local <computer-1> <serial-1> <wifi-1>"
    );
    // The product's own name, short names, numbers and localhost are never replaced
    assert_eq!(
        r.redact("pyrovision al 1000 localhost"),
        "pyrovision al 1000 localhost"
    );
    let sum = r.summary();
    assert_eq!(
        (
            sum["user names"],
            sum["computer names"],
            sum["serial numbers"],
            sum["Wi-Fi names"]
        ),
        (1, 1, 1, 1)
    );
}

#[test]
fn secret_values_and_arguments_are_hidden() {
    let v = hide_secret_values(json!({
        "a": {"Password": "x", "nested": [{"api_key": "y"}], "ok": "z"},
        "credentials_file": "/p", "port": 47989, "empty_token": null
    }));
    assert_eq!(
        v,
        json!({"a": {"Password": "<hidden>", "nested": [{"api_key": "<hidden>"}], "ok": "z"},
               "credentials_file": "<hidden>", "port": 47989, "empty_token": null})
    );
    let cfg = sanitize_host_config(json!({
        "devices": [{"device_id": "d", "token_sha256": "ab"}],
        "apps": [{"command": "x --secret s", "env": {"A": "1"}, "working_dir": "/home/x"}],
    }));
    assert_eq!(
        cfg,
        json!({"devices": [{"device_id": "d"}],
               "apps": [{"command": "x (2 arguments hidden)", "env": {"A": "<hidden>"},
                         "working_dir": "<hidden>"}]})
    );
    assert_eq!(
        scrub_secrets(
            &format!("a pw-12345 b\n{KEY_BLOCK}\nafter\n-----BEGIN CERTIFICATE-----\nok"),
            &["pw-12345".into(), "abc".into()]
        ),
        "a <secret-removed> b\n<private key removed>\nafter\n-----BEGIN CERTIFICATE-----\nok"
    );
    // Also as a JSON file holds it
    let tricky = r#"pw"with\slash"#.to_string();
    let json_text = serde_json::to_string(&json!({"x": format!("a {tricky} b")})).unwrap();
    assert_eq!(
        scrub_secrets(&json_text, &[tricky]),
        r#"{"x":"a <secret-removed> b"}"#
    );
    // A short secret goes only where it is a whole word
    assert_eq!(scrub_secrets("abc", &["abc".into()]), "<secret-removed>");
    assert_eq!(scrub_secrets("abcdef", &["abc".into()]), "abcdef");
    // A key block without an end takes the rest with it
    assert_eq!(
        scrub_secrets("x\n-----BEGIN RSA PRIVATE KEY-----\nAAAA", &[]),
        "x\n<private key removed>"
    );
}

#[test]
fn every_encoded_form_of_a_secret_goes() {
    let pw = "p@ss w'rd\"$x";
    let forms = [
        pw.to_string(),
        "p%40ss%20w%27rd%22%24x".to_string(),
        "p%40ss+w%27rd%22%24x".to_string(),
        "p%40ss%20w%27rd%22%24x".to_lowercase(),
        r#"p@ss w'\''rd"$x"#.to_string(),
        r#"p@ss w''rd"$x"#.to_string(),
        r#"p@ss w'rd\"\$x"#.to_string(),
        pyrovision_host_core::util::base64(pw.as_bytes()),
        format!(
            "…{}…",
            pyrovision_host_core::util::base64(format!("zz{pw}").as_bytes())
        ),
    ];
    for f in forms {
        let out = scrub_secrets(&format!("before {f} after"), &[pw.to_string()]);
        assert!(out.contains("<secret-removed>"), "{f}: {out}");
        assert!(
            !out.contains("w'rd") && !out.contains("w%27rd"),
            "{f}: {out}"
        );
    }
    // A short password is still found in base64 (4-character needles)
    let out = scrub_secrets(
        &pyrovision_host_core::util::base64(b"key=hunt ok"),
        &["hunt".into()],
    );
    assert!(out.contains("<secret-removed>"), "{out}");
}

/// PowerShell doubles the typographic single quotes (U+2018–U+201B) like `'`
/// (`command::ps_escape`): a password with one is found in the PowerShell script that
/// carries it (plain or encoded), as well as in its other forms.
#[test]
fn a_password_with_a_typographic_quote_goes_in_every_form() {
    let pw = "Jo\u{2019}s p\u{2018}w";
    let forms = pyrovision_host_core::diagnostics::secret_forms(pw);
    assert!(forms.contains(&"Jo\u{2019}\u{2019}s p\u{2018}\u{2018}w".to_string()));
    let script = format!(
        "& 'x.exe' --token {}",
        pyrovision_host_core::platform::command::ps_quote(pw)
    );
    let encoded = pyrovision_host_core::platform::command::powershell_encoded(&script);
    for text in [
        script.clone(),
        format!("powershell -EncodedCommand {encoded}"),
        serde_json::to_string(&json!({ "log": script })).unwrap(),
        format!("before {pw} after"),
    ] {
        let out = scrub_secrets(&text, &[pw.to_string()]);
        assert!(out.contains("<secret-removed>"), "{text}: {out}");
        assert!(
            !out.contains("Jo\u{2019}") && !out.contains("p\u{2018}"),
            "{text}: {out}"
        );
    }
}

#[test]
fn a_log_cut_inside_a_private_key_keeps_none_of_it() {
    // The reviewer's case: the newest bytes start inside the key body
    let log = format!(
        "line1\n-----BEGIN PRIVATE KEY-----\n{}\nSECRETKEYBODYLINE2SECRETKEYBODYLINE2\n\
         -----END PRIVATE KEY-----\nafter\n",
        "A".repeat(64)
    );
    let f = pyrovision_host_core::diagnostics::BundleFile {
        name: "engine.log".into(),
        about: String::new(),
        text: log.clone(),
        max_bytes: Some(log.len() - 40),
    };
    let out = pyrovision_host_core::diagnostics::finish_file(&f, &[], None);
    assert!(
        !out.contains("SECRETKEYBODY") && !out.contains("AAAAAAAA"),
        "{out}"
    );
    assert!(out.ends_with("after\n"), "{out}");
    // A journal whose line limit cut the BEGIN line off: the END line and the key lines
    // above it go, prefixes and all
    let cut = "Oct 25 host x[1]: MIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n\
               Oct 25 host x[1]: ORPHANKEYBODYLINEtwoORPHANKEYBODY\n\
               Oct 25 host x[1]: -----END RSA PRIVATE KEY-----\n\
               Oct 25 host x[1]: next line\n";
    let out = scrub_secrets(cut, &[]);
    assert_eq!(out, "<private key removed>\nOct 25 host x[1]: next line\n");
}

/// Health's firewall fix command reaches `health.json` whole, redaction or not: its
/// `-Program`, `-PolicyStore` and `-Profile` aren't read as passwords glued to `-p` (VM
/// report 2026-11-03-0010). Every `-P…` parameter in the Host's own scripts is in
/// `PS_P_PARAMETERS`, so none of them is either.
#[test]
fn the_firewall_fix_command_keeps_its_parameters() {
    use pyrovision_host_core::platform::command::{elevated_script, PS_P_PARAMETERS};
    use pyrovision_host_core::platform::required_ports;
    use pyrovision_host_core::platform::win_engine::{
        login_task_create_script, login_task_query_script,
    };
    use pyrovision_host_core::platform::win_firewall::{check_script, fix_script, wanted};
    let host = r"C:\Program Files\Pyrovision Host\pyrovision-host.exe";
    let engine = r"C:\Program Files\Pyrovision\Engine\sunshine.exe";
    let wants = wanted(
        &required_ports(47970),
        Some(engine),
        Some(host),
        pyrovision_host_core::platform::win_firewall::DEFAULT_BASE_PORT,
    );
    let script = fix_script(&wants, &[host], true, &["Pyrovision TCP"]);
    for p in ["-Program", "-PolicyStore", "-Profile", "-Protocol"] {
        assert!(script.contains(p), "{p} not in {script}");
    }
    assert_eq!(scrub_secrets(&script, &[]), script);
    for s in [
        script,
        check_script(&[host]),
        login_task_create_script(host),
        login_task_query_script(),
        elevated_script("x"),
    ] {
        for word in s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
            if let Some(name) = word.strip_prefix("-P").filter(|n| !n.is_empty()) {
                let name = format!("P{name}");
                assert!(
                    PS_P_PARAMETERS.contains(&name.as_str()),
                    "-{name} isn't in PS_P_PARAMETERS"
                );
            }
        }
    }
}

#[test]
fn secrets_found_by_their_form() {
    use pyrovision_host_core::diagnostics::scrub_secret_patterns as p;
    for (line, want) in [
        ("x --password hunter2 y", "x --password <secret-removed> y"),
        ("x --token=abc y", "x --token=<secret-removed> y"),
        ("x +password abc y", "x +password <secret-removed> y"),
        ("x API_KEY=abc y", "x API_KEY=<secret-removed> y"),
        (
            "systemd-run --setenv=A=b c d --setenv=E=f -- /bin/x",
            "systemd-run --setenv=A=<secret-removed> --setenv=E=<secret-removed> -- /bin/x",
        ),
        (
            r#"x --password "a b c" -v"#,
            r#"x --password "<secret-removed>" -v"#,
        ),
        (
            "GET / Authorization: Bearer abc.def",
            "GET / Authorization: <secret-removed>",
        ),
        ("curl -H Bearer tok", "curl -H Bearer <secret-removed>"),
        (
            "fetch https://u:pw@example.invalid/x",
            "fetch https://u:<secret-removed>@example.invalid/x",
        ),
        (
            "x '-EncodedCommand','QUJDREVGR0g=' y",
            "x '-EncodedCommand','<secret-removed>' y",
        ),
        // An option after a secret option ends its hiding and is read itself
        (
            "game --remember-password --password X1 -v",
            "game --remember-password --password <secret-removed> -v",
        ),
        (
            "game --save-credentials --token X2",
            "game --save-credentials --token <secret-removed>",
        ),
        (
            "game --no-auth --api-key X3 --fullscreen",
            "game --no-auth --api-key <secret-removed> --fullscreen",
        ),
        // Quoted `=` values, to their closing quote
        (
            r#"run --password="a b c" -x"#,
            r#"run --password="<secret-removed>" -x"#,
        ),
        (r#"PASSWORD="a b c" game"#, r#"PASSWORD="<secret-removed>" game"#),
        (r#"PASSWORD='a b' game"#, r#"PASSWORD='<secret-removed>' game"#),
        // Every query parameter
        (
            "GET /api?uuid=1&token=abc123def&key=K9&x=2 200",
            "GET /api?uuid=1&token=<secret-removed>&key=<secret-removed>&x=2 200",
        ),
        // `name:`, `name =`, `"name":` and `/name:value`
        ("password: hunter2xyz", "password: <secret-removed>"),
        ("password = hunter2xyz", "password = <secret-removed>"),
        (
            r#"{"password": "hunter2xyz", "user": "x"}"#,
            r#"{"password": "<secret-removed>", "user": "x"}"#,
        ),
        (r#"{"password":"hunter2xyz"}"#, r#"{"password":"<secret-removed>"}"#),
        ("run /password:hunter2xyz /v", "run /password:<secret-removed> /v"),
        // New name parts, -P and a value glued to -p
        ("x --pw a1 --pin 4829 --otp 123456 --authkey k", "x --pw <secret-removed> --pin <secret-removed> --otp <secret-removed> --authkey <secret-removed>"),
        ("mysql -P x1 -pHunter2", "mysql -P <secret-removed> -p<secret-removed>"),
        // The Host's own PowerShell parameters aren't glued passwords (any case); any other
        // word after -P still is, letters only or not
        (
            "Get-NetFirewallRule -PolicyStore PersistentStore -profile Private -PassThru",
            "Get-NetFirewallRule -PolicyStore PersistentStore -profile Private -PassThru",
        ),
        ("ipmitool -U root -Pcalvin", "ipmitool -U root -P<secret-removed>"),
        ("sqlcmd -U sa -Psecret", "sqlcmd -U sa -P<secret-removed>"),
        ("x -Ppassword", "x -P<secret-removed>"),
        ("x -Phunter", "x -P<secret-removed>"),
        ("x -Programs", "x -P<secret-removed>"),
        (
            "x -Password hunter2 -v",
            "x -P<secret-removed> <secret-removed> -v",
        ),
        // PowerShell's short forms of -EncodedCommand
        ("powershell -enc SQBFAFgAIAA", "powershell -enc <secret-removed>"),
        ("powershell -e SQBFAFgAIAAoAE4A", "powershell -e <secret-removed>"),
        ("grep -e pattern file", "grep -e pattern file"),
        // `-E K=v` and `--setenv K=v`
        ("systemd-run -E FOO=hunter2 --unit x", "systemd-run -E FOO=<secret-removed> --unit x"),
        // Not secret
        (
            "frame 1 of 2 --fullscreen --keyboard us",
            "frame 1 of 2 --fullscreen --keyboard us",
        ),
        ("at 12:34:56 port=47989 https://host/x", "at 12:34:56 port=47989 https://host/x"),
    ] {
        assert_eq!(p(line), want, "{line}");
    }
}

/// An unquoted password of several words: known values go first, so the pattern scan
/// never sees half of one.
#[test]
fn known_values_go_before_the_patterns() {
    let line = "Oct 25 h x[1]: running /usr/bin/old --password correct horse battery staple \
                --fullscreen: Failed\n";
    let out = scrub_secrets(line, &["correct horse battery staple".into()]);
    assert_eq!(
        out,
        "Oct 25 h x[1]: running /usr/bin/old --password <secret-removed> --fullscreen: Failed\n"
    );
    // The review's cases, each with the value the Host knows
    for (text, pw, want) in [
        (
            r#"run game --password="correct horse battery" -x"#,
            "correct horse battery",
            r#"run game --password="<secret-removed>" -x"#,
        ),
        (
            "h: game --token abcd efgh ijkl",
            "abcd efgh ijkl",
            "h: game --token <secret-removed>",
        ),
        (
            "h: Authorization: Basic c3Vuc2hpbmU6Y29ycmVjdCBob3JzZQ==",
            "correct horse",
            "h: Authorization: <secret-removed>",
        ),
    ] {
        assert_eq!(scrub_secrets(text, &[pw.to_string()]), want, "{text}");
    }
}

/// The app launch errors versions before this one logged hold the whole `systemd-run`
/// command line, its environment values and the app's arguments: in `host.log` it goes
/// whole, with nothing known about its values. Newer launch errors stay.
#[test]
fn old_launch_errors_lose_their_command_line() {
    let p = |t: &str| format!("2026-10-25T10:00:00+0000 pc pyrovision-host[42]: pyrovision: {t}\n");
    let text = [
        p(
            "couldn't start Game: systemd-run --user --collect --quiet --unit=app-x.service \
           -- /usr/bin/game --remember-password <redacted> hunter2xyz: Failed",
        ),
        p(
            "couldn't start Old: systemd-run --user -- /usr/bin/old --password correct horse \
           battery staple --fullscreen: Failed",
        ),
        p(
            "couldn't start Login: systemd-run --user --setenv=STEAM_PW=s3cret-env -- \
           /usr/bin/steam -login jamie hunter2pass: Failed",
        ),
        p("Game could not be started: systemd-run --user -- /usr/bin/g --pw a b: no"),
        p("couldn't start Game: game: systemd-run failed (exit status: 1): Unit failed"),
    ]
    .concat();
    let log = pyrovision_host_core::diagnostics::BundleFile {
        name: "host.log".into(),
        about: String::new(),
        text,
        max_bytes: Some(1 << 21),
    };
    let out = finish_file(&log, &[], None);
    for gone in [
        "hunter2xyz",
        "horse",
        "battery",
        "staple",
        "s3cret-env",
        "jamie",
        "hunter2pass",
        "--pw a b",
    ] {
        assert!(!out.contains(gone), "{gone} in\n{out}");
    }
    assert_eq!(
        out.matches("systemd-run <old launch command removed>")
            .count(),
        4,
        "{out}"
    );
    assert!(
        out.contains("couldn't start Game: game: systemd-run failed (exit status: 1): Unit failed"),
        "{out}"
    );
}

/// The review's log lines through the form scan alone (no known values).
#[test]
fn log_lines_from_the_review() {
    use pyrovision_host_core::diagnostics::scrub_secret_patterns as p;
    for (line, want) in [
        (
            "running game --remember-password --password hunter2xyz",
            "running game --remember-password --password <secret-removed>",
        ),
        (
            "running game --password='correct horse battery' --fullscreen",
            "running game --password='<secret-removed>' --fullscreen",
        ),
        ("password=hunter2xyz", "password=<secret-removed>"),
        (
            "GET /api?key=abc123def&pass=xyz12345 200",
            "GET /api?key=<secret-removed>&pass=<secret-removed> 200",
        ),
        (
            "GET https://h/api?access_token=abc123def",
            "GET https://h/api?access_token=<secret-removed>",
        ),
        (
            "sh -c 'game --password hunter2xyz'",
            "sh -c 'game --password <secret-removed>'",
        ),
        (
            r#"{"X-Api-Key": "abc123def"}"#,
            r#"{"X-Api-Key": "<secret-removed>"}"#,
        ),
        (
            r#"["game", "--password", "hunter2xyz"]"#,
            r#"["game", "--password", "<secret-removed>"]"#,
        ),
        (
            "systemd-run --setenv FOO=hunter2xyz --unit x",
            "systemd-run --setenv FOO=<secret-removed> --unit x",
        ),
        (
            "client_secret: hunter2xyz",
            "client_secret: <secret-removed>",
        ),
        (
            "Authorization:Bearer abc123def",
            "Authorization: <secret-removed>",
        ),
        ("--password\thunter2xyz", "--password\t<secret-removed>"),
        (
            "url postgres://admin:hunter2xyz@db/x",
            "url postgres://admin:<secret-removed>@db/x",
        ),
        ("-Pass hunter2xyz", "-P<secret-removed> <secret-removed>"),
        // An older version's `<redacted>` that may have hidden the wrong word: the
        // hiding goes on past it
        (
            "game --remember-password <redacted> hunter2xyz: Failed",
            "game --remember-password <redacted> <secret-removed>: Failed",
        ),
    ] {
        assert_eq!(p(line), want, "{line}");
    }
    // Best effort, as README.txt says: what no name or form marks stays
    // (unnamed values, a value on the next line, a space inside a URL's password, the
    // words after the first of an unquoted value)
    for (line, stays) in [
        ("Password for user sunshine is hunter2xyz", "hunter2xyz"),
        ("the token is abc123def", "abc123def"),
        ("--password\nhunter2xyz", "hunter2xyz"),
        ("url postgres://admin:hunter 2xyz@db/x", "hunter"),
        ("game --token abcd efgh ijkl", "efgh ijkl"),
    ] {
        assert!(p(line).contains(stays), "{line}");
    }
}

/// Long and hostile lines finish quickly and without recursion.
#[test]
fn scrubbing_is_linear() {
    let start = std::time::Instant::now();
    let encoded = "x -EncodedCommand AAAAAAAAAA ".repeat(40_000);
    let out = scrub_secrets(&encoded, &[]);
    assert!(!out.contains("AAAAAAAAAA"));
    let begins = "-----BEGIN ".repeat(190_000);
    let _ = scrub_secrets(&begins, &[]);
    let ends = "-----END PRIVATE KEY-----\n".repeat(80_000);
    let _ = scrub_secrets(&ends, &[]);
    let body = format!(
        "{}-----END PRIVATE KEY-----\n",
        "QUFBQUFBQUFBQUFBQUFBQUFB\n".repeat(80_000)
    );
    assert_eq!(scrub_secrets(&body, &[]), "<private key removed>\n");
    let opts = "-p ".repeat(300_000);
    let _ = scrub_secrets(&opts, &[]);
    let mut r = Redactor::new(&Personal::default());
    let mut ips = String::new();
    for i in 0..60_000u32 {
        ips.push_str(&format!(
            "8.{}.{}.{} ",
            (i >> 16) & 255,
            (i >> 8) & 255,
            i & 255
        ));
    }
    let _ = r.redact(&ips);
    // Generous for a debug build on a busy machine; the quadratic versions took minutes
    assert!(
        start.elapsed() < std::time::Duration::from_secs(60),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn command_line_arguments() {
    let a = |v: &[&str]| parse_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(
        a(&["out"]).unwrap(),
        CliArgs {
            dir: "out".into(),
            redact: None
        }
    );
    assert_eq!(a(&["--no-redact", "out"]).unwrap().redact, Some(false));
    assert_eq!(
        a(&["out", "--redact", "--redact"]).unwrap().redact,
        Some(true)
    );
    assert!(a(&[]).is_err());
    assert!(a(&["out", "--redact", "--no-redact"]).is_err());
    assert!(a(&["out", "other"]).is_err());
    assert!(a(&["out", "--upload"]).is_err());
}

#[test]
fn wifi_and_serial_sources() {
    assert_eq!(
        parse_nmcli_wifi(
            "Wired connection 1:802-3-ethernet\nCafe\\: Net:802-11-wireless\nlo:loopback\n"
        ),
        vec!["Cafe: Net".to_string()]
    );
    assert_eq!(
        iwd_network_name("Home Net.psk").as_deref(),
        Some("Home Net")
    );
    assert_eq!(
        iwd_network_name("=4361666521.open").as_deref(),
        Some("Cafe!")
    );
    assert_eq!(iwd_network_name("notes.txt"), None);
    assert_eq!(
        serial_of_display_id("edid:Test Make:Test Model:SN-TEST-0003").as_deref(),
        Some("SN-TEST-0003")
    );
    assert_eq!(
        serial_of_display_id("edid:Test Make:Test Model:@DP-1"),
        None
    );
    assert_eq!(serial_of_display_id("win:0x1"), None);
}

#[test]
fn every_mac_form_is_found() {
    let mut r = Redactor::new(&Personal::default());
    for (text, want) in [
        ("dev aa:bb:cc:dd:ee:01 ok", "dev <mac-1> ok"),
        // Followed by a colon, after a hex word and a colon, in brackets
        ("dev aa:bb:cc:dd:ee:01: ok", "dev <mac-1>: ok"),
        ("Bad:aa:bb:cc:dd:ee:01", "Bad:<mac-1>"),
        ("[AA:BB:CC:DD:EE:01]", "[<mac-1>]"),
        // Windows dashes, a USB interface's name, Cisco's dots, BlueZ's object path
        ("AA-BB-CC-DD-EE-01", "<mac-1>"),
        ("wlxaabbccddee01 up", "wlx<mac-1> up"),
        ("enxAABBCCDDEE02: carrier", "enx<mac-2>: carrier"),
        // Cisco's dots: a hex letter and a digit in every group, or a word such as MAC
        ("0a1b.2c3d.4e5f", "<mac-3>"),
        ("mac aabb.ccdd.ee01", "mac <mac-1>"),
        ("aabb.ccdd.ee01", "aabb.ccdd.ee01"),
        ("dead.beef.cafe", "dead.beef.cafe"),
        ("build 2026.1025.0413", "build 2026.1025.0413"),
        // Bare 12 hex digits and AABB:CCDD:EEFF only after such a word
        ("MAC aabbccddee01 bare", "MAC <mac-1> bare"),
        ("commit abcdef123456", "commit abcdef123456"),
        ("ether AABB:CCDD:EE01", "ether <mac-1>"),
        ("0A1B:2C3D:4E5F", "<mac-3>"),
        ("AABB:CCDD:EE01", "AABB:CCDD:EE01"),
        (
            "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_03 connected",
            "/org/bluez/hci0/dev_<mac-4> connected",
        ),
        // Not MACs: a fingerprint, a short row, a UUID, a time, version and interface
        // names that aren't hex
        // (8 such groups would be a valid IPv6 address, redacted as one)
        (
            "aa:bb:cc:dd:ee:ff:00:11:22:33",
            "aa:bb:cc:dd:ee:ff:00:11:22:33",
        ),
        ("aa:bb:cc", "aa:bb:cc"),
        (
            "a1b2c3d4-0000-4000-8000-00000000e001",
            "a1b2c3d4-0000-4000-8000-00000000e001",
        ),
        ("23:14:05", "23:14:05"),
        (
            "wlan0 wlxzzzzzzzzzzzz enp7s0",
            "wlan0 wlxzzzzzzzzzzzz enp7s0",
        ),
        // Text around that isn't ASCII
        ("·· wlxaabbccddee01 “ok” ··", "·· wlx<mac-1> “ok” ··"),
        ("00:00:00:00:00:00", "00:00:00:00:00:00"),
    ] {
        assert_eq!(r.redact(text), want, "{text}");
    }
}

#[test]
fn serials_go_by_field_whatever_their_length_and_by_text_when_long_enough() {
    let p = Personal {
        serials: vec!["0".into(), "1".into(), "16843009".into(), "123".into()],
        ..Default::default()
    };
    let system = pyrovision_host_core::diagnostics::BundleFile {
        name: "system.json".into(),
        about: String::new(),
        text: json!({"monitors": [
            {"connector": "DP-1", "make": "Test Make", "model": "Test Model", "serial": "0"},
            {"connector": "DP-2", "make": "Test Make", "model": "Other", "serial": "16843009"}
        ]})
        .to_string(),
        max_bytes: None,
    };
    let config = pyrovision_host_core::diagnostics::BundleFile {
        name: "host-config.json".into(),
        text: json!({"displays": {"edid:Test Make:Test Model:1": {"hidden": false}},
                     "monitor_numbers": {"edid:Test Make:Other:16843009": 2,
                                         "edid:Test Make:Third:@DP-3": 3}})
        .to_string(),
        ..system.clone()
    };
    let log = pyrovision_host_core::diagnostics::BundleFile {
        name: "engine.log".into(),
        text: "frame 0 of 1, 123 ms, monitor 16843009\n".into(),
        ..system.clone()
    };
    let mut r = Redactor::new(&p);
    let sys: Value = serde_json::from_str(&finish_file(&system, &[], Some(&mut r))).unwrap();
    assert_eq!(sys["monitors"][0]["serial"], "<serial-1>");
    assert_eq!(sys["monitors"][1]["serial"], "<serial-2>");
    assert_eq!(sys["monitors"][0]["make"], "Test Make");
    let cfg: Value = serde_json::from_str(&finish_file(&config, &[], Some(&mut r))).unwrap();
    let keys: Vec<String> = cfg["displays"]
        .as_object()
        .unwrap()
        .keys()
        .chain(cfg["monitor_numbers"].as_object().unwrap().keys())
        .cloned()
        .collect();
    assert!(
        keys.contains(&"edid:Test Make:Test Model:<serial-3>".to_string()),
        "{keys:?}"
    );
    assert!(
        keys.contains(&"edid:Test Make:Other:<serial-2>".to_string()),
        "{keys:?}"
    );
    assert!(
        keys.contains(&"edid:Test Make:Third:@DP-3".to_string()),
        "{keys:?}"
    );
    // In free text: an all-digit serial from 4 digits; 0, 1 and 123 would match too much
    assert_eq!(
        finish_file(&log, &[], Some(&mut r)),
        "frame 0 of 1, 123 ms, monitor <serial-2>\n"
    );
}

#[test]
fn device_names_go_and_only_listed_model_codes_stay() {
    use pyrovision_host_core::diagnostics::KNOWN_MODEL_CODES;
    assert!(KNOWN_MODEL_CODES.contains(&"AFTKRT"));
    // Names that look like codes are still names a user chose
    let p = Personal {
        device_names: vec![
            "Sam's Pixel".into(),
            "Living room TV".into(),
            "MOM-PC".into(),
            "SARAHS-LAPTOP".into(),
        ],
        ..Default::default()
    };
    let mut r = Redactor::new(&p);
    assert_eq!(
        r.redact("Sam's Pixel, living room tv, MOM-PC and SARAHS-LAPTOP stream; AFTKRT decodes"),
        // Numbered in the order they appear (one pass over the text)
        "<device-1>, <device-2>, <device-3> and <device-4> stream; AFTKRT decodes"
    );
    assert_eq!(r.summary()["device names"], 4);
}

#[tokio::test]
async fn discovery_keeps_only_listed_model_codes() {
    let h = Harness::new().await;
    h.host
        .store()
        .update(|c| {
            c.host_name = "testpc".into();
        })
        .unwrap();
    h.pair("tv-1").await;
    h.host.rename_device("tv-1", "AFTKRT").unwrap();
    h.pair("tv-2").await;
    h.host.rename_device("tv-2", "MOM-PC").unwrap();
    let p = Personal::discover(&h.host).await;
    assert!(
        p.device_names.contains(&"MOM-PC".to_string()),
        "{:?}",
        p.device_names
    );
    assert!(
        !p.device_names.contains(&"AFTKRT".to_string()),
        "{:?}",
        p.device_names
    );
}

#[test]
fn iwd_known_networks_from_iwctl() {
    use pyrovision_host_core::diagnostics::parse_iwctl_known_networks;
    // As iwctl prints it, colour codes included (made-up names)
    let out = "\u{1b}[0m                               Known Networks                               \n\
               --------------------------------------------------------------------------------\n\
               \u{1b}[1;90m  Name                              Security          Hidden   Last connected  \u{1b}[0m\n\
               --------------------------------------------------------------------------------\n\
               \u{20} Test Net One                      psk                        Oct 24, 9:10 PM \n\
               \u{20} Cafe Wifi 5G                      open                       Oct 1, 8:00 AM  \n\
               \n";
    assert_eq!(
        parse_iwctl_known_networks(out),
        vec!["Test Net One".to_string(), "Cafe Wifi 5G".to_string()]
    );
    assert!(parse_iwctl_known_networks("Waiting for IWD to start...\n").is_empty());
}

/// Scrubbing and redaction never panic on text that isn't ASCII, whatever the patterns
/// around it (a deterministic shuffle of fragments, multi-byte characters among them).
#[test]
fn scrubbing_and_redaction_survive_any_text() {
    let parts = [
        "·",
        "“",
        "”",
        "é",
        "日本",
        " ",
        "\n",
        ":",
        "-",
        "_",
        ".",
        "'",
        "\"",
        "=",
        "@",
        "/",
        "aa",
        "bb",
        "01",
        "ff",
        "wlx",
        "enx",
        "aabbccddee01",
        "dev_",
        "--token ",
        "--setenv=K=",
        "Authorization: ",
        "Bearer ",
        "https://u:",
        "-p ",
        "-----BEGIN PRIVATE KEY-----",
        "-----END PRIVATE KEY-----",
        "MIIEvQIBADANBgkqhkiG9w0B",
        "192.168.",
        "fe80::",
        "edid:M:N:",
        "<secret-removed>",
        "EncodedCommand','",
        "QUJD",
    ];
    let p = Personal {
        user_names: vec!["jdoe".into()],
        device_names: vec!["Sam's Pixel".into()],
        serials: vec!["SN-1234".into()],
        ..Default::default()
    };
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    for round in 0..3000 {
        let mut text = String::new();
        for _ in 0..(5 + round % 40) {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            text.push_str(parts[(seed % parts.len() as u64) as usize]);
        }
        let scrubbed = scrub_secrets(&text, &["pw·é".into(), "ab".into()]);
        let mut r = Redactor::new(&p);
        let _ = r.redact(&scrubbed);
        let f = pyrovision_host_core::diagnostics::BundleFile {
            name: "host.log".into(),
            about: String::new(),
            text: text.clone(),
            max_bytes: Some(1 + round % 50),
        };
        let _ = finish_file(&f, &["pw·é".into()], Some(&mut r));
    }
}

// ------------------------------------------------------------------ graphics chips

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A PC with two AMD chips (amdgpu both), as a Ryzen iGPU beside a Radeon card:
/// the iGPU probed first (card0, renderD128) and has nothing on its HDMI; the card is the
/// boot display with both monitors. Returns `/sys/class/drm` and a `pci.ids` excerpt.
fn two_amd_gpus(root: &Path) -> (PathBuf, PathBuf) {
    let drm = root.join("sys/class/drm");
    let chip = |card: &str, pci: &str, device: &str, boot: &str, render: &str| {
        let dev = drm.join(card).join("device");
        write(
            &dev.join("uevent"),
            &format!("DRIVER=amdgpu\nPCI_ID=1002:{device}\nPCI_SLOT_NAME={pci}\n"),
        );
        write(&dev.join("vendor"), "0x1002\n");
        write(&dev.join("device"), &format!("0x{device}\n"));
        write(&dev.join("boot_vga"), &format!("{boot}\n"));
        write(&dev.join("drm").join(render).join("dev"), "226:128\n");
        write(&dev.join("drm").join(card).join("dev"), "226:0\n");
    };
    chip("card0", "0000:7c:00.0", "164e", "0", "renderD128");
    chip("card1", "0000:03:00.0", "744c", "1", "renderD129");
    for (conn, status) in [
        ("card0-HDMI-A-1", "disconnected"),
        ("card0-DP-3", "disconnected"),
        ("card1-DP-1", "connected"),
        ("card1-DP-2", "connected"),
        ("card1-HDMI-A-2", "disconnected"),
    ] {
        write(&drm.join(conn).join("status"), &format!("{status}\n"));
    }
    write(&drm.join("renderD128").join("dev"), "226:128\n");
    write(&drm.join("version"), "drm 1.1.0 20060810\n");
    let ids = root.join("pci.ids");
    write(
        &ids,
        "# excerpt\n0ffe  Other vendor\n\t744c  Not this one\n\
         1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\
         \t164e  Raphael [Radeon 610M]\n\
         \t744c  Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]\n\
         \t\t1002 0b01  A board partner's card\n\
         1022  Advanced Micro Devices, Inc. [AMD]\n\t164e  Not a GPU\n",
    );
    (drm, ids)
}

#[test]
fn two_amd_gpus_stay_two_chips() {
    use pyrovision_host_core::gpu::{hyprland_gpu, scan};
    let root = temp("gpus");
    let (drm, ids) = two_amd_gpus(&root);
    let missing = root.join("no-pci.ids");
    let gpus = scan(&drm, &[&missing, &ids]);
    assert_eq!(gpus.len(), 2, "{gpus:?}");
    let (igpu, card) = (&gpus[0], &gpus[1]);
    assert_eq!(igpu.card, "card0");
    assert_eq!(igpu.pci.as_deref(), Some("0000:7c:00.0"));
    assert_eq!(igpu.boot_vga, Some(false));
    assert_eq!(igpu.render_node.as_deref(), Some("/dev/dri/renderD128"));
    assert!(igpu.outputs.is_empty(), "{:?}", igpu.outputs);
    assert_eq!(igpu.name.as_deref(), Some("AMD Raphael [Radeon 610M]"));
    assert_eq!(card.card, "card1");
    assert_eq!(card.pci.as_deref(), Some("0000:03:00.0"));
    assert_eq!(card.vendor.as_deref(), Some("0x1002"));
    assert_eq!(card.device.as_deref(), Some("0x744c"));
    assert_eq!(card.boot_vga, Some(true));
    assert_eq!(card.render_node.as_deref(), Some("/dev/dri/renderD129"));
    assert_eq!(card.outputs, ["DP-1", "DP-2"]);
    assert_eq!(
        card.name.as_deref(),
        Some("AMD Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]")
    );
    // Without a PCI id list the chips keep everything but their names
    let bare = scan(&drm, &[&missing]);
    assert_eq!(bare.len(), 2);
    assert!(bare.iter().all(|g| g.name.is_none()));
    assert_eq!(bare[1].pci.as_deref(), Some("0000:03:00.0"));

    // Hyprland (aquamarine) draws on the boot display, unless AQ_DRM_DEVICES names a card
    assert_eq!(hyprland_gpu(&gpus, None), Some(1));
    assert_eq!(hyprland_gpu(&gpus, Some("")), Some(1));
    // An entry must resolve to a path, as in aquamarine: a bare `card0` names nothing
    assert_eq!(hyprland_gpu(&gpus, Some("card0")), None);
    assert_eq!(hyprland_gpu(&gpus, Some("/dev/dri/card-none:card0")), None);
    #[cfg(unix)]
    {
        let dri = root.join("dri");
        std::fs::create_dir_all(&dri).unwrap();
        std::fs::write(dri.join("card0"), "").unwrap();
        std::os::unix::fs::symlink(dri.join("card0"), dri.join("pci-link-card")).unwrap();
        let list = format!(
            "{}:{}",
            dri.join("card-none").display(),
            dri.join("pci-link-card").display()
        );
        assert_eq!(hyprland_gpu(&gpus, Some(&list)), Some(0));
    }
    // A laptop's built-in panel wins over the boot display
    let mut laptop = gpus.clone();
    laptop[0].outputs = vec!["eDP-1".into()];
    assert_eq!(hyprland_gpu(&laptop, None), Some(0));
    // No boot display and two chips: unknown
    let mut neither = gpus.clone();
    neither[1].boot_vga = Some(false);
    assert_eq!(hyprland_gpu(&neither, None), None);
    assert_eq!(hyprland_gpu(&neither[..1], None), Some(0));

    // The bundle keeps the addresses, render nodes and PCI ids through redaction (the
    // engine's line as patch 0200 writes it)
    let system = pyrovision_host_core::diagnostics::BundleFile {
        name: "system.json".into(),
        about: String::new(),
        text: serde_json::to_string_pretty(&json!({"gpus": gpus, "desktop_gpu": "card1"})).unwrap(),
        max_bytes: None,
    };
    let log = pyrovision_host_core::diagnostics::BundleFile {
        name: "engine.log".into(),
        text: "[2026-11-23 12:00:00.000]: Info: render device: /dev/dri/renderD129 \
               (0000:03:00.0, 1002:744c; reason: compositor main device)\n"
            .into(),
        ..system.clone()
    };
    let mut r = Redactor::new(&Personal::default());
    let sys: Value = serde_json::from_str(&finish_file(&system, &[], Some(&mut r))).unwrap();
    assert_eq!(sys["gpus"][0]["pci"], "0000:7c:00.0");
    assert_eq!(sys["gpus"][1]["pci"], "0000:03:00.0");
    assert_eq!(sys["gpus"][1]["render_node"], "/dev/dri/renderD129");
    assert_eq!(sys["gpus"][1]["outputs"], json!(["DP-1", "DP-2"]));
    let out = finish_file(&log, &[], Some(&mut r));
    assert!(
        out.contains("renderD129 (0000:03:00.0, 1002:744c; reason: compositor main device)"),
        "{out}"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn bundle_never_lists_the_link_identity_key() {
    use pyrovision_host_core::diagnostics::NEVER_INCLUDED;
    use pyrovision_host_core::link_identity::KEY_FILE;
    // A file store, so the key is on disk beside host.json
    let settings = temp("linkkey");
    std::fs::create_dir_all(&settings).unwrap();
    let store = Store::open(&settings.join("host.json"))
        .unwrap()
        .without_fsync();
    let h = Harness::with_store(store, |_| {}).await;
    let key = std::fs::read_to_string(settings.join(KEY_FILE)).unwrap();
    let body: String = key.lines().filter(|l| !l.starts_with("-----")).collect();
    for redact in [Some(true), Some(false)] {
        let (dir, out) = bundle(&h, &Personal::default(), redact).await;
        let files = read_bundle(&dir);
        for (name, text) in with_stdout(&files, &out) {
            assert!(!name.contains(KEY_FILE), "{name}");
            assert!(!text.contains(&body[..40]), "{name} holds the key");
        }
    }
    assert!(NEVER_INCLUDED.contains("the encryption key"));
}
