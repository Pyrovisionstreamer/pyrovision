//! "Send a report…": the report's files and their redaction, the zip it saves, and the
//! prefilled issue form's URL (encoding, size cap, allowlist). The fake platform only: no
//! browser or file manager opens, nothing goes to the network. Every identifier here is
//! made up.

mod common;

use common::*;
use pyrovision_host_core::diagnostics::{BundleFile, Personal, RedactGroup};
use pyrovision_host_core::model::Monitor;
use pyrovision_host_core::report::{
    check_issue_url, issue_text, issue_url, read_zip, shown_path, Draft, Facts, Reports, Saved,
    ISSUE_FORM, MAX_URL_BYTES, REPORTS_DIR,
};
use pyrovision_host_core::report::{check_issue_url_for, issue_form_for, ReportTarget};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use url::Url;

const USER_NAME: &str = "tester-jane";
const COMPUTER: &str = "testbox-77";
const SERIAL: &str = "SN-TEST-0001";
const LAN_IP: &str = "10.20.30.40";
const MAC: &str = "0a:1b:2c:3d:4e:5f";
const WIFI: &str = "Test Wifi Net";
const SECRET: &str = "tok-SECRET-123";

fn temp(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-report-{name}-{}",
        pyrovision_host_core::store::random_uuid()
    ))
}

fn file(name: &str, text: &str) -> BundleFile {
    BundleFile {
        name: name.into(),
        about: format!("about {name}"),
        text: text.into(),
        max_bytes: None,
    }
}

/// A draft with one of each personal detail and a secret, as `diagnostics::collect` and
/// `Personal::discover` would give it.
fn draft() -> Draft {
    let files = vec![
        file(
            "summary.json",
            r#"{"host": {"version": "0.1.0", "commit": "abc123", "platform": "linux-hyprland", "os": "linux"},
                "packages": {"pyrovision-host": "2:0.1.0.e16-2", "pyrovision-engine": "2:0.1.0.e16-2"},
                "engine": {"version": "2.0.2-pyrovision.16"}}"#,
        ),
        file(
            "system.json",
            &format!(
                r#"{{"os": "Arch Linux", "kernel": "7.2.8", "gpus": [{{"vendor": "0x1002"}}],
                    "monitors": [{{"make": "Test Make", "model": "Test Model", "serial": "{SERIAL}"}}]}}"#
            ),
        ),
        file(
            "engine.log",
            &format!(
                "client {LAN_IP} from {MAC} on {COMPUTER}, home /home/{USER_NAME}, wifi {WIFI}\n\
                 monitor Test Make Test Model {SERIAL}\nwebhook {SECRET}\n"
            ),
        ),
    ];
    let personal = Personal {
        user_names: vec![USER_NAME.into()],
        computer_names: vec![COMPUTER.into()],
        serials: vec![SERIAL.into()],
        wifi_names: vec![WIFI.into()],
        device_names: vec![],
    };
    Draft::new(files, personal, vec![SECRET.into()], 1_793_542_953)
}

const PERSONAL: &[&str] = &[USER_NAME, COMPUTER, SERIAL, LAN_IP, MAC, WIFI];

fn all() -> BTreeSet<RedactGroup> {
    RedactGroup::all()
}

#[test]
fn every_detail_is_removed_by_default_and_the_preview_lists_every_file() {
    let mut d = draft();
    let p = d.preview(&all());
    let names: Vec<&str> = p.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        ["summary.json", "system.json", "engine.log", "README.txt"]
    );
    assert!(p.groups.iter().all(|g| g.removed), "{:?}", p.groups);
    let found: BTreeMap<RedactGroup, usize> = p.groups.iter().map(|g| (g.id, g.found)).collect();
    for g in [
        RedactGroup::Users,
        RedactGroup::Computers,
        RedactGroup::Serials,
        RedactGroup::Ips,
        RedactGroup::Macs,
        RedactGroup::Wifi,
    ] {
        assert_eq!(found[&g], 1, "{g:?}: {found:?}");
    }
    assert_eq!(found[&RedactGroup::Devices], 0);
    assert_eq!(
        p.total_bytes,
        p.files.iter().map(|f| f.bytes).sum::<usize>()
    );
    for f in &p.files {
        let text = d.file(&all(), &f.name).unwrap();
        assert_eq!(text.len(), f.bytes, "{}", f.name);
        for v in PERSONAL.iter().chain([&SECRET]) {
            assert!(!text.contains(v), "{} holds {v}:\n{text}", f.name);
        }
    }
    let log = d.file(&all(), "engine.log").unwrap();
    assert!(
        log.contains("client <lan-ip-1> from <mac-1> on <computer-1>"),
        "{log}"
    );
    assert!(log.contains("<secret-removed>"), "{log}");
    // Make and model stay
    assert!(log.contains("Test Make Test Model <serial-1>"), "{log}");
    assert!(d.file(&all(), "nope.txt").is_none());
}

#[test]
fn unticked_kinds_stay_and_the_readme_says_which() {
    let mut d = draft();
    let keep_ips: BTreeSet<RedactGroup> = all()
        .into_iter()
        .filter(|g| *g != RedactGroup::Ips)
        .collect();
    let p = d.preview(&keep_ips);
    let ips = p.groups.iter().find(|g| g.id == RedactGroup::Ips).unwrap();
    assert!(!ips.removed);
    assert_eq!(ips.found, 1, "found counts don't depend on the choice");
    let log = d.file(&keep_ips, "engine.log").unwrap();
    assert!(log.contains(LAN_IP), "{log}");
    assert!(!log.contains(MAC) && !log.contains(COMPUTER), "{log}");
    assert!(!log.contains(SECRET), "secrets go whatever the choice");
    let readme = d.file(&keep_ips, "README.txt").unwrap();
    assert!(
        readme.contains("NOT removed, as chosen: IP addresses"),
        "{readme}"
    );

    // Serials alone: the JSON field and the text
    let only_serials: BTreeSet<RedactGroup> = [RedactGroup::Serials].into();
    let sys = d.file(&only_serials, "system.json").unwrap();
    assert!(!sys.contains(SERIAL) && sys.contains("<serial-1>"), "{sys}");
    let log = d.file(&only_serials, "engine.log").unwrap();
    assert!(log.contains(LAN_IP) && log.contains(COMPUTER) && !log.contains(SERIAL));

    // Nothing removed: the details stay, secrets still go, and the README says so
    let none = BTreeSet::new();
    let log = d.file(&none, "engine.log").unwrap();
    for v in PERSONAL {
        assert!(log.contains(v), "{v}: {log}");
    }
    assert!(!log.contains(SECRET));
    assert!(d
        .file(&none, "README.txt")
        .unwrap()
        .contains("were NOT removed"));
    // Back to the default
    assert!(!d.file(&all(), "engine.log").unwrap().contains(LAN_IP));
}

#[test]
fn the_zip_holds_exactly_the_previewed_files() {
    let mut d = draft();
    let dir = temp("zip").join(REPORTS_DIR);
    let home = dir.parent().unwrap().to_path_buf();
    let saved = d.save(&all(), &dir, 1_793_542_953, &[(home, "~")]).unwrap();
    assert_eq!(saved.file_name, "pyrovision-report-20261101-142233.zip");
    assert_eq!(saved.path, dir.join(&saved.file_name));
    assert_eq!(
        saved.shown_path,
        format!(
            "~{0}reports{0}{1}",
            std::path::MAIN_SEPARATOR,
            saved.file_name
        )
    );
    let bytes = std::fs::read(&saved.path).unwrap();
    assert_eq!(saved.bytes, bytes.len() as u64);
    let entries = read_zip(&bytes).unwrap();
    let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "pyrovision-report-20261101-142233/summary.json",
            "pyrovision-report-20261101-142233/system.json",
            "pyrovision-report-20261101-142233/engine.log",
            "pyrovision-report-20261101-142233/README.txt",
        ]
    );
    for (name, data) in &entries {
        let short = name.rsplit('/').next().unwrap();
        assert_eq!(
            String::from_utf8(data.clone()).unwrap(),
            d.file(&all(), short).unwrap(),
            "{name}"
        );
    }
    // A second save in the same second never overwrites the first
    let again = d.save(&all(), &dir, 1_793_542_953, &[]).unwrap();
    assert_eq!(again.file_name, "pyrovision-report-20261101-142233-1.zip");
    assert!(again
        .shown_path
        .starts_with("pyrovision-report-20261101-142233-1.zip (in the"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&saved.path), 0o600);
        assert_eq!(mode(&dir), 0o700);
    }
}

#[test]
fn facts_come_from_the_summary_and_system_files() {
    let d = draft();
    let f = d.facts();
    assert_eq!(f.host_version, "0.1.0");
    assert_eq!(f.host_commit, "abc123");
    assert_eq!(f.platform, "linux-hyprland");
    assert_eq!(f.os, "Arch Linux (kernel 7.2.8)");
    assert_eq!(f.engine_version.as_deref(), Some("2.0.2-pyrovision.16"));
    assert_eq!(f.gpu, "AMD");
    assert_eq!(f.packages["pyrovision-host"], "2:0.1.0.e16-2");
    let none = Facts::from_files(&[]);
    assert_eq!(none.gpu, "unknown");
    assert_eq!(none.engine_version, None);
}

fn saved(facts: Facts, removed: BTreeSet<RedactGroup>) -> Saved {
    Saved {
        path: "/home/tester-jane/.local/state/pyrovision/reports/r.zip".into(),
        folder: "/home/tester-jane/.local/state/pyrovision/reports".into(),
        file_name: "r.zip".into(),
        shown_path: "~/.local/state/pyrovision/reports/r.zip".into(),
        bytes: 1,
        removed,
        facts,
        issue_title: String::new(),
        issue_text: String::new(),
        public: false,
    }
}

fn query(url: &Url) -> BTreeMap<String, String> {
    url.query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

#[test]
fn the_form_url_is_prefilled_and_encoded() {
    let mut facts = draft().facts().clone();
    // Characters that would break a query if not encoded
    facts.os = "Arch & Linux #1 ?x=y\nz".into();
    let s = saved(facts, all());
    let url = issue_url(&s).unwrap();
    assert!(
        url.as_str()
            .starts_with(&format!("{ISSUE_FORM}?template=report.yml&")),
        "{url}"
    );
    assert!(url.as_str().len() <= MAX_URL_BYTES);
    check_issue_url(&url).unwrap();
    assert!(!url.as_str().contains(' ') && !url.as_str().contains('\n'));
    assert!(url.fragment().is_none(), "a # in a value stays encoded");
    let q = query(&url);
    assert_eq!(q["template"], "report.yml");
    // The running build's version (crate::VERSION), not the facts file's
    assert_eq!(
        q["title"],
        format!(
            "Report: Pyrovision {} on linux-hyprland",
            pyrovision_host_core::VERSION
        )
    );
    assert!(
        q["versions"].contains("- Engine: 2.0.2-pyrovision.16"),
        "{}",
        q["versions"]
    );
    assert!(q["versions"].contains("pyrovision-host 2:0.1.0.e16-2"));
    assert!(q["versions"].contains("TV app:"));
    // A newline in a value is flattened, the rest comes back as it was
    assert!(
        q["system"].contains("- OS: Arch & Linux #1 ?x=y z"),
        "{}",
        q["system"]
    );
    assert!(q["system"].contains("- GPU: AMD"));
    assert!(
        q["removed"].starts_with("All: user names"),
        "{}",
        q["removed"]
    );
    assert!(q["report-file"].contains("Attach the file: ~/.local/state/pyrovision/reports/r.zip"));
    // The body repeats it for a repository without the form, with a What happened section
    assert!(q["body"].contains("### What happened?"));
    assert!(q["body"].contains("### Versions"));
    assert!(q["body"].contains("Attach the file: ~/"));
    // Never the full path with the user's name
    assert!(!url.as_str().contains("tester-jane"));
}

#[test]
fn the_removed_line_names_what_was_kept() {
    let facts = draft().facts().clone();
    let t = issue_text(&saved(facts.clone(), BTreeSet::new()), 200);
    assert!(
        t.removed.starts_with("None: the file still has"),
        "{}",
        t.removed
    );
    let t = issue_text(
        &saved(facts, [RedactGroup::Ips, RedactGroup::Macs].into()),
        200,
    );
    assert!(
        t.removed
            .starts_with("IP addresses, MAC addresses. Kept: user names"),
        "{}",
        t.removed
    );
}

#[test]
fn a_huge_value_never_makes_the_url_too_long() {
    let mut facts = draft().facts().clone();
    facts.os = "é".repeat(20_000);
    facts.gpu = "<>&\"'".repeat(5_000);
    for i in 0..500 {
        facts
            .packages
            .insert(format!("pkg-{i}-{}", "x".repeat(300)), "v".repeat(300));
    }
    facts.engine_version = Some("%".repeat(10_000));
    let mut s = saved(facts, all());
    s.shown_path = "ü".repeat(10_000);
    let url = issue_url(&s).unwrap();
    assert!(
        url.as_str().len() <= MAX_URL_BYTES,
        "{}",
        url.as_str().len()
    );
    check_issue_url(&url).unwrap();
    let q = query(&url);
    assert!(q["system"].contains('…'));
    assert!(q["versions"].matches("pkg-").count() <= 4);
}

#[test]
fn only_the_report_form_passes_the_allowlist() {
    let ok = format!("{ISSUE_FORM}?template=report.yml&title=x&body=y");
    check_issue_url(&Url::parse(&ok).unwrap()).unwrap();
    check_issue_url(&Url::parse(ISSUE_FORM).unwrap()).unwrap();
    for bad in [
        "http://github.com/Pyrovisionstreamer/pyrovision-tester-reports/issues/new",
        "https://github.com.evil.example/Pyrovisionstreamer/pyrovision-tester-reports/issues/new",
        "https://github.com@evil.example/Pyrovisionstreamer/pyrovision-tester-reports/issues/new",
        "https://user:pw@github.com/Pyrovisionstreamer/pyrovision-tester-reports/issues/new",
        "https://github.com:8443/Pyrovisionstreamer/pyrovision-tester-reports/issues/new",
        "https://gist.github.com/Pyrovisionstreamer/pyrovision-tester-reports/issues/new",
        "https://github.com/Pyrovisionstreamer/other-repo/issues/new",
        "https://github.com/Pyrovisionstreamer/pyrovision-tester-reports/issues/1",
        "https://github.com/Pyrovisionstreamer/pyrovision-tester-reports/issues/new/../../x",
        "https://github.com/Pyrovisionstreamer/pyrovision-tester-reports/issues/new#x",
        "https://github.com/Pyrovisionstreamer/pyrovision-tester-reports/issues/new?assignees=me",
        "file:///etc/passwd",
        "javascript:alert(1)",
    ] {
        let Ok(u) = Url::parse(bad) else { continue };
        assert!(check_issue_url(&u).is_err(), "{bad} passed");
    }
    let long = format!("{ISSUE_FORM}?body={}", "x".repeat(MAX_URL_BYTES));
    assert!(check_issue_url(&Url::parse(&long).unwrap()).is_err());
}

/// The tester repository's form, kept in the development tree's docs/ folder, has a field for
/// every value the URL fills. A public snapshot has no docs/ folder at all, and only there is
/// that comparison skipped; in the development tree a missing form fails.
#[test]
fn the_published_form_has_every_prefilled_field() {
    let url = issue_url(&saved(draft().facts().clone(), all())).unwrap();
    assert!(url
        .query_pairs()
        .any(|(k, v)| k == "template" && v == pyrovision_host_core::report::ISSUE_TEMPLATE));
    assert!(pyrovision_host_core::report::ISSUE_TEMPLATE == "report.yml");
    let docs = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs");
    if !std::path::Path::new(docs).exists() {
        eprintln!("skipped: no docs/ folder at {docs} (a public snapshot has no tester form)");
        return;
    }
    let path = format!("{docs}/testing/tester-reports-repo/.github/ISSUE_TEMPLATE/report.yml");
    let form = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    for (k, _) in url.query_pairs() {
        if ["template", "title", "body"].contains(&k.as_ref()) {
            continue;
        }
        assert!(
            form.contains(&format!("id: {k}\n")),
            "report.yml has no field {k}"
        );
    }
}

/// The public repository's form (`.github/ISSUE_TEMPLATE/report.yml`; the development tree
/// keeps it in a `public/` folder that lands at a public snapshot's root) has the same
/// fields, so a public build's prefill works the same way.
#[test]
fn the_public_form_has_every_prefilled_field() {
    // The private tree has the overlay folder public/; a public snapshot has it at its root
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
    let dir = if std::path::Path::new(&format!("{root}/public")).exists() {
        "public/.github"
    } else {
        ".github"
    };
    let path = format!("{root}/{dir}/ISSUE_TEMPLATE/report.yml");
    let form = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let target = ReportTarget::public("example-owner/example-repo");
    let (url, _) = issue_form_for(&saved(draft().facts().clone(), all()), target).unwrap();
    for (k, _) in url.query_pairs() {
        if ["template", "title", "body"].contains(&k.as_ref()) {
            continue;
        }
        assert!(
            form.contains(&format!("id: {k}\n")),
            "the public report.yml has no field {k}"
        );
    }
}

/// A tester build (the tests are one) opens the private tester repo; a public build's target
/// is the public repository's form, and each target's check refuses the other's address.
#[test]
fn the_report_target_decides_the_form() {
    assert_eq!(ReportTarget::current(), ReportTarget::TESTER);
    assert_eq!(ReportTarget::TESTER.form(), ISSUE_FORM);
    let public = ReportTarget::public("example-owner/example-repo");
    let s = saved(draft().facts().clone(), all());
    let (url, _) = issue_form_for(&s, public).unwrap();
    assert!(url.as_str().starts_with(
        "https://github.com/example-owner/example-repo/issues/new?template=report.yml&"
    ));
    check_issue_url_for(&url, public).unwrap();
    assert!(
        check_issue_url(&url).is_err(),
        "a tester build opens only the tester form"
    );
    let tester = issue_url(&s).unwrap();
    assert!(tester.as_str().starts_with(ISSUE_FORM));
    assert!(check_issue_url_for(&tester, public).is_err());
}

#[test]
fn shown_paths_hide_the_home_folder() {
    let sep = std::path::MAIN_SEPARATOR;
    let home = PathBuf::from("/home/tester-jane");
    let p = home.join(".local/state/pyrovision/reports/r.zip");
    assert_eq!(
        shown_path(&p, &[(home.clone(), "~")]),
        format!("~{sep}.local{sep}state{sep}pyrovision{sep}reports{sep}r.zip")
    );
    // Elsewhere: the file name only
    assert_eq!(
        shown_path(&PathBuf::from("/srv/tester-jane/r.zip"), &[(home, "~")]),
        "r.zip (in the Host's reports folder)"
    );
    // An empty abbreviation never matches everything
    assert_eq!(
        shown_path(&PathBuf::from("/x/r.zip"), &[(PathBuf::new(), "~")]),
        "r.zip (in the Host's reports folder)"
    );
}

/// The whole flow on the fake platform: prepare, save under the state folder, open the
/// form and the folder (recorded by the fake, nothing opens).
#[tokio::test]
async fn the_dialog_flow_saves_and_opens_only_the_form_and_the_folder() {
    let h = Harness::new().await;
    h.fake.state.lock().unwrap().monitors = vec![Monitor {
        connector: "DP-1".into(),
        make: "Test Make".into(),
        model: "Test Model".into(),
        serial: SERIAL.into(),
        width: 2560,
        height: 1440,
        refresh: 60.0,
        ..Default::default()
    }];
    h.fake.state.lock().unwrap().engine_log = Some(format!(
        "client {LAN_IP} from {MAC} on testpc, login {KEY}\n"
    ));
    let reports = Reports::default();
    // Nothing to open before a save
    assert!(reports.open_form(&h.host).await.is_err());
    assert!(reports.preview(1, &[]).await.is_err(), "no draft yet");

    let p = reports.prepare(&h.host).await.unwrap();
    assert!(p.groups.iter().all(|g| g.removed));
    assert!(p.files.iter().any(|f| f.name == "engine.log"));
    assert!(p.files.iter().any(|f| f.name == "README.txt"));
    let found = |g: RedactGroup| p.groups.iter().find(|x| x.id == g).unwrap().found;
    assert!(found(RedactGroup::Ips) >= 1);
    assert!(
        found(RedactGroup::Computers) >= 1,
        "the Host's own name for the PC"
    );
    assert!(found(RedactGroup::Serials) >= 1);

    let every: Vec<RedactGroup> = RedactGroup::ALL.to_vec();
    let log = reports
        .file(p.draft_id, &every, "engine.log")
        .await
        .unwrap();
    assert!(
        !log.contains(LAN_IP) && !log.contains(MAC) && !log.contains(KEY),
        "{log}"
    );
    assert!(reports
        .file(p.draft_id, &[], "engine.log")
        .await
        .unwrap()
        .contains(LAN_IP));

    let saved = reports.save(&h.host, p.draft_id, &every).await.unwrap();
    assert_eq!(saved.folder, h.state_dir.join(REPORTS_DIR));
    assert!(saved.path.is_file());
    let entries = read_zip(&std::fs::read(&saved.path).unwrap()).unwrap();
    for (name, data) in &entries {
        let text = String::from_utf8_lossy(data);
        for v in [LAN_IP, MAC, SERIAL, KEY] {
            assert!(!text.contains(v), "{name} holds {v}");
        }
    }

    let opened = reports.open_form(&h.host).await.unwrap();
    let url = Url::parse(&opened).unwrap();
    check_issue_url(&url).unwrap();
    reports.show_file(&h.host).await.unwrap();
    let log = h.fake.state.lock().unwrap().opened.clone();
    assert_eq!(
        log,
        [
            format!("url {opened}"),
            format!("folder {}", saved.folder.display())
        ]
    );
    for v in [LAN_IP, MAC, SERIAL, KEY, "testpc"] {
        assert!(!opened.contains(v), "the form URL holds {v}");
    }

    // Closing forgets the draft; the saved file stays and can still be shown
    reports.close(p.draft_id);
    assert!(reports.preview(p.draft_id, &every).await.is_err());
    reports.show_file(&h.host).await.unwrap();
    assert!(saved.path.is_file());
}

#[test]
fn two_chips_of_one_vendor_stay_two() {
    let facts = |gpus: &str| {
        Facts::from_files(&[file("system.json", &format!(r#"{{"gpus": {gpus}}}"#))]).gpu
    };
    // A Ryzen iGPU beside a Radeon card: both AMD, by name
    assert_eq!(
        facts(
            r#"[{"card": "card0", "pci": "0000:7c:00.0", "vendor": "0x1002", "device": "0x164e",
                 "name": "AMD Raphael [Radeon 610M]"},
                {"card": "card1", "pci": "0000:03:00.0", "vendor": "0x1002", "device": "0x744c",
                 "name": "AMD Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]"}]"#
        ),
        "AMD Raphael [Radeon 610M] + AMD Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]"
    );
    // No names (no PCI id list, or an older bundle): the device ids tell them apart
    assert_eq!(
        facts(
            r#"[{"vendor": "0x1002", "device": "0x164e"}, {"vendor": "0x1002", "device": "0x744c"}]"#
        ),
        "AMD (0x164e) + AMD (0x744c)"
    );
    // One chip listed twice (same address): once
    assert_eq!(
        facts(
            r#"[{"pci": "0000:03:00.0", "vendor": "0x1002"}, {"pci": "0000:03:00.0", "vendor": "0x1002"}]"#
        ),
        "AMD"
    );
    assert_eq!(
        facts(r#"[{"vendor": "0x10de"}, {"vendor": "0x1002"}]"#),
        "NVIDIA + AMD"
    );
}
