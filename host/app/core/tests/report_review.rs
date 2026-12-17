//! "Send a report…", the review of 2026-11-01: draft ids, the zip's safety (temporary
//! name, private folder, entry names, timestamps), what the issue shows, and redaction of
//! what a report removes by default (emails, accented names, short and other accounts' home
//! folders, the engine's name for the PC, name variants). The fake platform only, no
//! network. Every identifier here is made up.

mod common;

use common::*;
use pyrovision_host_core::diagnostics::{BundleFile, Personal, RedactGroup, Redactor};
use pyrovision_host_core::report::{
    issue_form, read_zip, remove_old_reports, remove_stale_parts, safe_entry_name, write_zip,
    Draft, Reports, REPORTS_DIR, REPORTS_KEPT,
};
use serde_json::json;
use std::path::PathBuf;

fn temp(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-review-{name}-{}",
        pyrovision_host_core::store::random_uuid()
    ))
}

/// The probe's personal details (review 2026-11-01).
fn probe_personal() -> Personal {
    Personal {
        user_names: vec![
            "morgan".into(),
            "Jérôme Dupré".into(),
            "Jérôme".into(),
            "Dupré".into(),
            "jo".into(),
        ],
        computer_names: vec!["deskpc".into()],
        serials: vec![],
        wifi_names: vec!["Castellane Home".into()],
        device_names: vec!["Living Room TV".into()],
    }
}

fn redact(text: &str) -> String {
    Redactor::new(&probe_personal()).redact(text)
}

fn assert_gone(out: &str, values: &[&str]) {
    let low = out.to_lowercase();
    for v in values {
        assert!(!low.contains(&v.to_lowercase()), "{v:?} left in {out:?}");
    }
}

#[test]
fn emails_go_whole_and_unit_names_stay() {
    let out = redact(
        "user morgan.castellane@example.com and mc1987@example.net, <a.b+c@mail.example.org>.",
    );
    assert_gone(
        &out,
        &[
            "morgan",
            "example.com",
            "mc1987",
            "example.net",
            "mail.example",
        ],
    );
    assert!(
        out.contains("user <email-1> and <email-2>, <<email-3>>."),
        "{out}"
    );
    let out = redact("window title: Inbox (3) - morgan@example.com - Gmail — Brave");
    assert_eq!(out, "window title: Inbox (3) - <email-1> - Gmail — Brave");
    // systemd's units and other at-signs aren't addresses
    let out = redact("user@1000.service started; app@2.socket; a@b; x@localhost; v1.2@3.4");
    assert_eq!(
        out,
        "user@1000.service started; app@2.socket; a@b; x@localhost; v1.2@3.4"
    );
    // Untick emails: they stay (the user name inside still goes)
    let only: std::collections::BTreeSet<RedactGroup> = [RedactGroup::Users].into();
    let out = Redactor::only(&probe_personal(), &only).redact("mail mc1987@example.net");
    assert_eq!(out, "mail mc1987@example.net");
}

#[test]
fn accented_names_go_in_any_case() {
    let out = redact("JÉRÔME DUPRÉ logged in; jérôme too; Dupré, DUPRÉ and dupré");
    assert_gone(&out, &["jérôme", "dupré"]);
    assert!(
        out.starts_with("<user-1> logged in; <user-2> too;"),
        "{out}"
    );
    // The full name and its parts each keep one number, whatever the case
    assert_eq!(out.matches("<user-3>").count(), 3, "{out}");
    // Lowercasing that changes a character's length doesn't shift the match
    let p = Personal {
        user_names: vec!["dupré".into()],
        ..Default::default()
    };
    let out = Redactor::new(&p).redact("İİ DUPRÉ İ");
    assert_eq!(out, "İİ <user-1> İ");
}

#[test]
fn home_folders_lose_their_account_name_whoever_it_is() {
    let out = redact("cfg /home/jo/.config and /home/morgan/x; /var/home/someone/.cache");
    assert_eq!(
        out,
        // Home folders go before names, in the order they appear
        "cfg /home/<user-1>/.config and /home/<user-2>/x; /var/home/<user-3>/.cache"
    );
    // The account name whole, dots and all, with a known name's number
    let mut r = Redactor::new(&probe_personal());
    assert_eq!(
        r.redact("/home/morgan.castellane/x then morgan"),
        "/home/<user-1>/x then <user-2>"
    );
    let mut r = Redactor::new(&probe_personal());
    assert_eq!(
        r.redact("morgan at /home/morgan/x"),
        "<user-1> at /home/<user-1>/x"
    );
    // Windows and macOS account names with spaces, up to the next separator
    let out = redact(r"C:\Users\Jane Smith\AppData and /Users/Mary Ann/Library");
    assert_eq!(
        out,
        r"C:\Users\<user-1>\AppData and /Users/<user-2>/Library"
    );
    // Without a separator after it on the line, the name stops at the space
    assert_eq!(
        redact(r"cd C:\Users\Jane Smith"),
        r"cd C:\Users\<user-1> Smith"
    );
    // Only where a path starts: never a URL's or an API's path
    for kept in [
        "GET /api/users/42 200",
        "https://example.com/home/index.html",
        "x/home/y",
        r"share\\server\users\bob",
    ] {
        assert_eq!(redact(kept), kept);
    }
    for (path, want) in [
        ("HOME=/home/zed/x", "HOME=/home/<user-1>/x"),
        ("\"/home/zed\"", "\"/home/<user-1>\""),
        ("(/var/home/zed)", "(/var/home/<user-1>)"),
        ("C:/Users/zed/x", "C:/Users/<user-1>/x"),
        ("/home/zed", "/home/<user-1>"),
    ] {
        assert_eq!(redact(path), want);
    }
    let out =
        redact(r"C:\Users\Jérôme\AppData and c:\users\al\x and C:\\Users\\bo\\y /Users/mac/z");
    assert_gone(&out, &["Jérôme", r"\al\", r"\\bo", "/mac/"]);
    assert!(out.contains(r"C:\Users\<user-"), "{out}");
    // Shared folders aren't accounts
    let out = redact(r"C:\Users\Public\Desktop /home/<user-1>/x");
    assert_eq!(out, r"C:\Users\Public\Desktop /home/<user-1>/x");
    // jo alone, outside a path, is too short to look for
    assert_eq!(redact("jo said hi"), "jo said hi");
}

#[test]
fn round_three_review_cases() {
    // Non-ASCII addresses, and file names with an @ in them
    let out =
        redact("idn: jörg@example.de and jane@exämple.de; icons: logo@2x.png a@b.json c@d.conf");
    assert_eq!(
        out,
        "idn: <email-1> and <email-2>; icons: logo@2x.png a@b.json c@d.conf"
    );
    // A device name's no-space form inside a dotted identifier is a package, not the TV;
    // the name itself, written as it is, still goes
    let p = Personal {
        device_names: vec!["Fire TV".into()],
        ..Default::default()
    };
    let mut r = Redactor::new(&p);
    assert_eq!(
        r.redact("com.amazon.firetv firetv fire-tv Fire TV"),
        "com.amazon.firetv <device-1> <device-1> <device-1>"
    );
    // The engine's and Moonlight's own names are never personal
    let p = Personal {
        computer_names: vec!["Sunshine".into(), "Apollo".into(), "Vibepollo".into()],
        device_names: vec!["Moonlight".into()],
        ..Default::default()
    };
    let text = "Sunshine Apollo Vibepollo Moonlight";
    assert_eq!(Redactor::new(&p).redact(text), text);
    // A final sigma is a sigma
    let p = Personal {
        user_names: vec!["Σωκράτης".into()],
        ..Default::default()
    };
    assert_eq!(
        Redactor::new(&p).redact("ΣΩΚΡΆΤΗΣ σωκράτης"),
        "<user-1> <user-1>"
    );
}

/// One pass for all names: 60 device names over a 2 MB log stays quick (it took 4.3 s in a
/// release build with a pass per name). Generous: debug builds and busy CI.
#[test]
fn many_names_over_a_big_log_are_one_pass() {
    let p = Personal {
        user_names: vec!["morgan".into(), "Morgan Castellane".into()],
        computer_names: vec!["deskpc".into()],
        wifi_names: vec!["Castellane Home".into()],
        device_names: (0..60).map(|i| format!("Living Room TV {i}")).collect(),
        ..Default::default()
    };
    let line = "2026-11-01 info engine: client Living Room TV 3 connected from 198.51.100.20 \
                /home/morgan/.config ok\n";
    let text = line.repeat(2 * 1024 * 1024 / line.len());
    let t = std::time::Instant::now();
    let out = Redactor::new(&p).redact(&text);
    let took = t.elapsed();
    assert!(!out.contains("Living Room TV 3") && !out.contains("morgan"));
    assert!(took < std::time::Duration::from_secs(20), "took {took:?}");
}

#[test]
fn name_variants_and_the_computer_go() {
    let out = redact("deskpc.local deskpc-2 DESKPC http://deskpc:47990");
    assert_eq!(
        out,
        "<computer-1>.local <computer-1>-2 <computer-1> http://<computer-1>:47990"
    );
    let out =
        redact("connected to CastellaneHome / castellane home / Castellane_Home / castellane-home");
    assert_eq!(
        out,
        "connected to <wifi-1> / <wifi-1> / <wifi-1> / <wifi-1>"
    );
    let out = redact("client 'Living Room TV' (living-room-tv) livingroomtv living_room_tv");
    assert_eq!(
        out,
        "client '<device-1>' (<device-1>) <device-1> <device-1>"
    );
    let out = redact("ip 192.168.7.20 fe80::1c2d:3e4f:5a6b:7c8d%enp5s0 public 203.0.113.9");
    assert_eq!(out, "ip <lan-ip-1> <lan-ip6-1>%enp5s0 public <ip-1>");
}

#[tokio::test]
async fn the_engines_name_for_the_pc_is_a_computer_name() {
    let h = Harness::new().await;
    h.engine
        .state
        .lock()
        .unwrap()
        .config
        .insert("sunshine_name".into(), json!("Morgans-Gaming-Rig"));
    let p = Personal::discover(&h.host).await;
    assert!(
        p.computer_names.iter().any(|n| n == "Morgans-Gaming-Rig"),
        "{:?}",
        p.computer_names
    );
}

#[tokio::test]
async fn a_stale_draft_id_changes_nothing() {
    let h = Harness::new().await;
    let reports = Reports::default();
    // Two dialogs opened one after the other while the first still collects: the first
    // one's draft is dropped, the second one's stays
    let (first, second) = tokio::join!(reports.prepare(&h.host), reports.prepare(&h.host));
    assert!(first.is_err(), "the older prepare gives way");
    let p = second.unwrap();
    let every = RedactGroup::ALL.to_vec();
    // The closed dialog's close, preview and save are ignored or refused
    reports.close(p.draft_id - 1);
    assert!(reports.preview(p.draft_id - 1, &every).await.is_err());
    assert!(reports.save(&h.host, p.draft_id - 1, &every).await.is_err());
    assert!(reports.preview(p.draft_id, &every).await.is_ok());
    // A later prepare, then the earlier dialog's close: the new draft stays
    let p2 = reports.prepare(&h.host).await.unwrap();
    assert!(p2.draft_id > p.draft_id);
    reports.close(p.draft_id);
    assert!(reports.preview(p2.draft_id, &every).await.is_ok());
    let saved = reports.save(&h.host, p2.draft_id, &every).await.unwrap();
    assert!(saved.issue_text.contains("### What happened?"));
    reports.close(p2.draft_id);
    assert!(reports.preview(p2.draft_id, &every).await.is_err());
}

fn small_draft() -> Draft {
    Draft::new(
        vec![BundleFile {
            name: "engine.log".into(),
            about: "the log".into(),
            text: "log of /home/other-person and /home/tester-jane\n".into(),
            max_bytes: None,
        }],
        Personal {
            user_names: vec!["tester-jane".into()],
            ..Default::default()
        },
        vec![],
        1_793_542_953,
    )
}

#[test]
fn the_zip_appears_whole_or_not_at_all_in_a_private_folder() {
    let home = temp("home");
    // A state folder whose path names the user, outside any abbreviation's reach but the
    // home folder's
    let dir = home.join("tester-jane").join(REPORTS_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let all = RedactGroup::all();
    let mut d = small_draft();
    let saved = d
        .save(&all, &dir, 1_793_542_953, &[(home.clone(), "~")])
        .unwrap();
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        std::slice::from_ref(&saved.file_name),
        "no temporary file is left"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "an existing folder is made private");
    }
    // The issue's path: home abbreviated, and the user name left in it removed with the
    // number it has in the files (`<user-2>`, after other-person)
    let sep = std::path::MAIN_SEPARATOR;
    assert_eq!(
        saved.shown_path,
        format!("~{sep}<user-2>{sep}reports{sep}{}", saved.file_name)
    );
    // The dialog shows exactly what the form gets
    let (_, t) = issue_form(&saved).unwrap();
    assert_eq!(saved.issue_title, t.title);
    assert_eq!(saved.issue_text, t.body);
    assert!(saved
        .issue_text
        .contains(&format!("Attach the file: ~{sep}<user-2>{sep}")));
    assert!(!saved.issue_text.contains("tester-jane"));

    // A save that fails (the folder is a file) leaves nothing behind
    let blocked = temp("blocked");
    std::fs::write(&blocked, b"x").unwrap();
    assert!(small_draft().save(&all, &blocked, 1, &[]).is_err());
}

#[test]
fn stale_part_files_go_after_a_day() {
    let dir = temp("parts");
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join(".pyrovision-report-20261101-000000-0.zip.part");
    let other = dir.join("notes.zip.part");
    std::fs::write(&part, b"half").unwrap();
    std::fs::write(&other, b"not ours").unwrap();
    let now = std::time::SystemTime::now();
    // A fresh one may be another save's, still writing
    remove_stale_parts(&dir, now);
    assert!(part.exists());
    remove_stale_parts(&dir, now + std::time::Duration::from_secs(2 * 86_400));
    assert!(!part.exists());
    assert!(other.exists(), "only the Host's own temporary files go");
}

/// Old reports don't pile up: a save keeps the newest [`REPORTS_KEPT`], always its own.
#[test]
fn old_reports_go_past_the_cap() {
    let dir = temp("cap");
    std::fs::create_dir_all(&dir).unwrap();
    let t0 = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let names: Vec<String> = (0..REPORTS_KEPT + 3)
        .map(|i| format!("pyrovision-report-20261206-1200{i:02}.zip"))
        .collect();
    for (i, n) in names.iter().enumerate() {
        let f = std::fs::File::create(dir.join(n)).unwrap();
        f.set_modified(t0 + std::time::Duration::from_secs(i as u64))
            .unwrap();
    }
    let other = dir.join("notes.zip");
    std::fs::write(&other, b"not ours").unwrap();
    // The one just saved stays even when its time says it is the oldest
    remove_old_reports(&dir, &names[0], REPORTS_KEPT);
    let left: std::collections::BTreeSet<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    let mut want: std::collections::BTreeSet<String> = names[names.len() - (REPORTS_KEPT - 1)..]
        .iter()
        .cloned()
        .collect();
    want.insert(names[0].clone());
    want.insert("notes.zip".into());
    assert_eq!(left, want);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn zip_entries_must_stay_inside_the_folder() {
    for bad in [
        "",
        "/etc/passwd",
        "../x",
        "a/../../x",
        "a/./b",
        "a//b",
        r"a\b",
        "C:x",
        "a\nb",
        "a\u{7f}b",
    ] {
        assert!(!safe_entry_name(bad), "{bad:?}");
        let mut out = Vec::new();
        let err = write_zip(&mut out, &[(bad.to_string(), b"x".to_vec())], 1).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        assert!(out.is_empty(), "nothing written for {bad:?}");
    }
    assert!(safe_entry_name("pyrovision-report-1/crash/crash-1.txt"));
    // The extended timestamp (0x5455) carries the UTC time, and the zip still reads back
    let mut out = Vec::new();
    write_zip(
        &mut out,
        &[("r/a.txt".into(), b"hello".to_vec())],
        1_793_542_953,
    )
    .unwrap();
    let mut marker = vec![0x55, 0x54, 5, 0, 1];
    marker.extend_from_slice(&1_793_542_953u32.to_le_bytes());
    assert_eq!(
        out.windows(marker.len())
            .filter(|w| *w == marker.as_slice())
            .count(),
        2
    );
    assert_eq!(
        read_zip(&out).unwrap(),
        [("r/a.txt".to_string(), b"hello".to_vec())]
    );
}
