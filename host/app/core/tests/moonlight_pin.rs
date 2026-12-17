//! Entering a plain Moonlight's PIN in the Host window (Devices), against the mock engine:
//! who waits, Pair, Cancel, the errors in plain words, and that only the window asks.

mod common;

use common::*;
use pyrovision_host_core::error::{Code, Error};
use std::time::Duration;

const PAIR_A: &str = "0123456789abcdef0123456789abcdef";
const PAIR_B: &str = "fedcba9876543210fedcba9876543210";
/// Made up, and in nothing else the tests log.
const PIN: &str = "7391";

/// `text` without the mock engine's loopback addresses: its port is random, and 37391 holds the
/// PIN (CI 2026-11-12: "http://127.0.0.1:37391: Connection refused" failed the check).
fn without_ports(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("127.0.0.1:") {
        out.push_str(&rest[..at]);
        rest = rest[at + "127.0.0.1:".len()..].trim_start_matches(|c: char| c.is_ascii_digit());
    }
    out.push_str(rest);
    out
}

async fn harness() -> Harness {
    let h = Harness::new().await;
    h.host.set_ui_visible(true);
    h
}

fn pin_asks(h: &Harness) -> u32 {
    h.engine.state.lock().unwrap().pin_asks
}

#[tokio::test]
async fn code_devices_are_the_clients_no_device_owns() {
    let h = harness().await;
    // One pairing: the device's own client, which its own row handles
    let paired = h.pair_with("tv-1", Some(TV_CERT)).await;
    assert!(paired.get("engine").is_some(), "{paired}");
    let own: Vec<String> = h
        .engine
        .state
        .lock()
        .unwrap()
        .clients
        .iter()
        .map(|c| c.uuid.clone())
        .collect();
    assert_eq!(own.len(), 1);
    assert!(h.host.code_devices().await.unwrap().is_empty());
    assert!(h.host.unpair_code_device(&own[0]).await.is_err());
    assert!(h.host.rename_code_device(&own[0], "x").await.is_err());
    assert!(h.engine.state.lock().unwrap().unpairs.is_empty());

    h.engine.state.lock().unwrap().clients.push(MockClient {
        uuid: "code-1".into(),
        name: "roth".into(),
        cert: String::new(),
        perm: 0,
    });
    let listed = h.host.code_devices().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].uuid.as_str(), listed[0].name.as_str()),
        ("code-1", "Device")
    );

    // Rename sends the whole record back with the new name, cleaned
    let name = h
        .host
        .rename_code_device("code-1", " De\u{202e}sk ")
        .await
        .unwrap();
    assert_eq!(name, "Desk");
    assert_eq!(h.host.code_devices().await.unwrap()[0].name, "Desk");
    assert!(h
        .host
        .rename_code_device("code-1", " \u{200b} ")
        .await
        .is_err());
    assert!(h
        .host
        .rename_code_device("code-1", &"a".repeat(129))
        .await
        .is_err());

    h.host.unpair_code_device("code-1").await.unwrap();
    assert!(h.host.code_devices().await.unwrap().is_empty());
    assert_eq!(h.engine.state.lock().unwrap().unpairs, ["code-1"]);
    // Gone already: what the person asked for
    h.host.unpair_code_device("code-1").await.unwrap();
    // The device's own client is still there
    assert_eq!(h.engine.state.lock().unwrap().clients.len(), 1);
}

#[tokio::test]
async fn unpairing_an_unknown_code_device_is_done() {
    let h = harness().await;
    h.host.unpair_code_device("nobody").await.unwrap();
    assert_eq!(h.engine.state.lock().unwrap().unpairs, ["nobody"]);
}

#[tokio::test]
async fn a_paired_device_without_a_noted_client_stays_off_the_code_list() {
    let h = harness().await;
    // Paired with no certificate: its client isn't noted, and it paired with a code
    h.pair_with("tv-1", None).await;
    let name = h.host.devices()[0].device_name.clone();
    let add = |uuid: &str, name: &str| {
        h.engine.state.lock().unwrap().clients.push(MockClient {
            uuid: uuid.into(),
            name: name.into(),
            cert: String::new(),
            perm: 0,
        });
    };
    add("tv-client", &name);
    add("laptop", "Surface laptop");
    let listed = h.host.code_devices().await.unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].uuid, "laptop");
    // Noted now, and refused as the device's own
    assert!(h.host.unpair_code_device("tv-client").await.is_err());
    assert!(h.engine.state.lock().unwrap().unpairs.is_empty());
    assert_eq!(h.host.code_devices().await.unwrap().len(), 1);
    // A later client with that name isn't the device's: its client is known now
    add("second", &name);
    assert_eq!(h.host.code_devices().await.unwrap().len(), 2);
    h.host.unpair_code_device("second").await.unwrap();
}

#[tokio::test]
async fn two_clients_with_a_devices_name_are_hidden_but_not_adopted() {
    let h = harness().await;
    h.pair_with("tv-1", None).await;
    let name = h.host.devices()[0].device_name.clone();
    for uuid in ["a", "b"] {
        h.engine.state.lock().unwrap().clients.push(MockClient {
            uuid: uuid.into(),
            name: name.clone(),
            cert: String::new(),
            perm: 0,
        });
    }
    assert!(h.host.code_devices().await.unwrap().is_empty());
    assert!(h.host.unpair_code_device("a").await.is_err());
    h.engine.state.lock().unwrap().clients.push(MockClient {
        uuid: "c".into(),
        name: "Desk".into(),
        cert: String::new(),
        perm: 0,
    });
    // Renaming a code device to that name would make it pass for the TV
    let e = h.host.rename_code_device("c", &name).await.unwrap_err();
    assert_eq!(e.message, "A paired device has that name. Use another.");
}

#[tokio::test]
async fn pairing_with_a_code_refuses_a_paired_devices_name() {
    // The TV paired through the PIN fallback (no engine client noted): known by its name
    let h = harness().await;
    h.pair_with("tv-1", None).await;
    let name = h.host.devices()[0].device_name.clone();
    h.engine.add_pairing(PAIR_A, "Phone", "192.0.2.60");
    let e = h.host.pair_moonlight(PAIR_A, PIN, &name).await.unwrap_err();
    assert_eq!(e.message, "A paired device has that name. Use another.");
    assert!(h.engine.state.lock().unwrap().clients.is_empty());
    // Its own name is fine
    assert_eq!(
        h.host.pair_moonlight(PAIR_A, PIN, "").await.unwrap(),
        "Phone"
    );
}

#[tokio::test]
async fn the_log_view_keeps_the_newest_part_of_a_big_log() {
    let h = harness().await;
    let line = format!("{}\n", "x".repeat(99));
    h.engine.state.lock().unwrap().log = format!("oldest\n{}newest\n", line.repeat(10_000));
    let log = h.host.engine_log_view().await.unwrap();
    assert!(log.len() <= 256 * 1024, "{}", log.len());
    assert!(log.ends_with("newest\n") && !log.contains("oldest"));
}

#[tokio::test]
async fn the_display_helpers_log_follows_the_engines_scrubbed() {
    let h = harness().await;
    // Linux: none
    let log = h.host.engine_log_view().await.unwrap();
    assert!(!log.contains("Display helper"));
    let files = pyrovision_host_core::diagnostics::collect(&h.host).await;
    assert!(!files.iter().any(|f| f.name == "display-helper.log"));
    // Windows: the helper's own log, with a made-up secret in it
    h.fake.state.lock().unwrap().display_helper_log = Some(format!(
        "[helper] applied the layout\n[helper] token={}\n",
        "tok-made-up-1234567890abcdef1234567890"
    ));
    let log = h.host.engine_log_view().await.unwrap();
    let (engine, helper) = log.split_once("== Display helper ==").unwrap();
    assert!(engine.contains("Found HEVC encoder"));
    assert!(helper.contains("[helper] applied the layout"));
    assert!(
        !helper.contains("tok-made-up-1234567890abcdef1234567890"),
        "{helper}"
    );
    let files = pyrovision_host_core::diagnostics::collect(&h.host).await;
    assert!(files.iter().any(|f| f.name == "display-helper.log"));
}

#[tokio::test]
async fn restore_displays_ends_the_stream_and_asks_the_engine() {
    let h = harness().await;
    h.engine.state.lock().unwrap().display_restore_answer = Some((true, true));
    // With no stream it still asks
    h.host.restore_displays().await.unwrap();
    assert_eq!(h.engine.state.lock().unwrap().display_restores, 1);

    h.engine.set_streaming(true);
    h.host.restore_displays().await.unwrap();
    let s = h.engine.state.lock().unwrap();
    assert_eq!(s.display_restores, 2);
    let quit = s.calls.iter().position(|(_, p)| p == "/api/apps/close");
    let restore = s
        .calls
        .iter()
        .rposition(|(_, p)| p == "/api/display/terminate_virtual");
    assert!(quit.is_some() && quit < restore, "{:?}", s.calls);
}

#[tokio::test]
async fn restore_displays_says_when_it_did_not_work() {
    let h = harness().await;
    h.engine.state.lock().unwrap().display_restore_answer = Some((false, false));
    let e = h.host.restore_displays().await.unwrap_err();
    assert_eq!(
        e.message,
        "Pyrovision Engine couldn't remove its displays. Restart the PC."
    );
    h.engine.state.lock().unwrap().display_restore_answer = Some((true, false));
    let e = h.host.restore_displays().await.unwrap_err();
    assert!(
        e.message.starts_with("No monitor came back yet."),
        "{}",
        e.message
    );
    // An engine without the route (Linux) is an error too, not silence
    h.engine.state.lock().unwrap().display_restore_answer = None;
    assert!(h.host.restore_displays().await.is_err());
}

#[tokio::test]
async fn the_log_view_is_scrubbed_like_a_report() {
    let h = harness().await;
    // The Host learns the key by asking the engine something
    h.host.code_devices().await.unwrap();
    let key = KEY;
    h.engine.state.lock().unwrap().log = format!(
        "line one\nAuthorization: Bearer {key}\n-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----\nlast line\n"
    );
    let log = h.host.engine_log_view().await.unwrap();
    assert!(
        log.contains("line one") && log.ends_with("last line\n"),
        "{log}"
    );
    assert!(!log.contains(key), "{log}");
    assert!(!log.contains("abc"), "{log}");
}

#[tokio::test]
async fn a_waiting_client_is_listed() {
    let h = harness().await;
    assert!(h.host.moonlight_requests().await.waiting.is_empty());
    h.engine
        .add_pairing(PAIR_B, "Surface laptop", "::ffff:192.0.2.61");
    let r = h.host.moonlight_requests().await;
    assert_eq!(r.problem, None);
    assert_eq!(r.waiting.len(), 1);
    assert_eq!(r.waiting[0].id, PAIR_B);
    assert_eq!(r.waiting[0].name, "Surface laptop");
    assert_eq!(r.waiting[0].address, "192.0.2.61");
}

#[tokio::test]
async fn the_stock_names_read_moonlight() {
    let h = harness().await;
    // The engine lists "roth" as "Device" (patch 0067); older engines' "Legacy Moonlight
    // Client" and "Moonlight Client" (no name), and one that lists "roth", read the same
    for stock in [
        "roth",
        "Legacy Moonlight Client",
        "Moonlight Client",
        "  ",
        "",
    ] {
        h.engine.state.lock().unwrap().pairings.clear();
        h.engine.add_pairing(PAIR_A, stock, "192.0.2.60");
        let r = h.host.moonlight_requests().await;
        assert_eq!(r.waiting[0].name, "Device", "{stock:?}");
    }
    h.engine.state.lock().unwrap().pairings[0].name = "roth".into();
    assert_eq!(h.host.moonlight_requests().await.waiting[0].name, "Device");
}

#[tokio::test]
async fn a_name_loses_control_and_format_characters_and_fits_the_engine() {
    let h = harness().await;
    let listed = |name: &str| {
        let h = &h;
        let name = name.to_string();
        async move {
            h.engine.state.lock().unwrap().pairings.clear();
            h.engine.add_pairing(PAIR_A, &name, "192.0.2.60");
            h.host.moonlight_requests().await.waiting[0].name.clone()
        }
    };
    assert_eq!(
        listed("Sur\u{202e}face\u{200b}\n lap\u{7}top\u{feff}").await,
        "Surface laptop"
    );
    assert_eq!(listed("\u{202e}\u{200f}").await, "Device");
    assert_eq!(listed("\u{202e}roth\u{200b}").await, "Device");

    // Joiners and direction marks stay: these names need them
    for kept in [
        "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}",
        "\u{915}\u{94d}\u{200d}\u{937}",
        "\u{1f469}\u{200d}\u{1f4bb} laptop",
        "\u{5d0}\u{200f} Desk\u{200e} 2",
        "Desk\u{fe0f}",
    ] {
        assert_eq!(listed(kept).await, kept);
    }
    // Nothing to see is no name
    for blank in [
        "\u{3164}",
        "\u{2800}\u{2800}",
        "\u{115f}\u{1160}",
        "\u{34f}",
        "\u{fe0f}\u{e0100}",
        "\u{200d}\u{200f} \u{200c}",
    ] {
        assert_eq!(listed(blank).await, "Device", "{blank:?}");
    }
    assert_eq!(listed("\u{200e}Legacy Moonlight Client").await, "Device");

    // A default over the engine's limit is cut on a character, so it goes through untouched
    let long = "é".repeat(100);
    let name = listed(&long).await;
    assert_eq!(name.len(), 128);
    assert_eq!(name, "é".repeat(64));
    assert_eq!(h.host.pair_moonlight(PAIR_A, PIN, "").await.unwrap(), name);

    // What's typed is cleaned too
    h.engine.add_pairing(PAIR_B, "roth", "192.0.2.60");
    let got = h.host.pair_moonlight(PAIR_B, PIN, "De\u{202e}sk").await;
    assert_eq!(got.unwrap(), "Desk");
}

#[tokio::test]
async fn one_client_waits_at_a_time_and_cancel_makes_room() {
    let h = harness().await;
    assert!(h.engine.request_pairing(PAIR_A, "roth", "192.0.2.60"));
    // Another client is refused (the engine's 429) while the first's request is listed
    assert!(!h.engine.request_pairing(PAIR_B, "roth", "192.0.2.61"));
    let r = h.host.moonlight_requests().await;
    assert_eq!(r.waiting.len(), 1);
    assert_eq!(r.waiting[0].id, PAIR_A);

    h.host.cancel_moonlight(PAIR_A).await.unwrap();
    assert!(h.engine.request_pairing(PAIR_B, "roth", "192.0.2.61"));
    let r = h.host.moonlight_requests().await;
    assert_eq!(r.waiting[0].id, PAIR_B);

    // The same client asking again replaces its request: a new id, the same address
    assert!(h.engine.request_pairing(PAIR_A, "roth", "192.0.2.61"));
    let r = h.host.moonlight_requests().await;
    assert_eq!(r.waiting.len(), 1);
    assert_eq!(r.waiting[0].id, PAIR_A);
    assert_eq!(r.waiting[0].address, "192.0.2.61");
}

#[tokio::test]
async fn the_correct_pin_pairs_with_the_engines_default_rights() {
    let h = harness().await;
    h.engine.add_pairing(PAIR_A, "roth", "192.0.2.60");
    h.engine.state.lock().unwrap().expected_pin = Some(PIN.into());
    let name = h
        .host
        .pair_moonlight(PAIR_A, PIN, " Surface laptop ")
        .await
        .unwrap();
    assert_eq!(name, "Surface laptop");
    assert!(h.host.moonlight_requests().await.waiting.is_empty());
    let s = h.engine.state.lock().unwrap();
    assert_eq!(
        s.pins,
        vec![(PAIR_A.into(), PIN.into(), "Surface laptop".into())]
    );
    assert_eq!(s.clients.len(), 1);
    assert_eq!(s.clients[0].name, "Surface laptop");
    // The engine's default stands (patches 0053, 0055): the Host doesn't touch the perm
    assert_eq!(s.clients[0].perm, PERM_DEFAULT);
    assert!(s.client_updates.is_empty());
}

#[tokio::test]
async fn an_empty_name_keeps_the_clients_own() {
    let h = harness().await;
    h.engine.add_pairing(PAIR_A, "Surface laptop", "192.0.2.60");
    let own = h.host.pair_moonlight(PAIR_A, PIN, "  ").await.unwrap();
    assert_eq!(own, "Surface laptop");
    h.engine.add_pairing(PAIR_B, "roth", "192.0.2.61");
    let stock = h.host.pair_moonlight(PAIR_B, PIN, "").await.unwrap();
    assert_eq!(stock, "Device");
}

#[tokio::test]
async fn a_wrong_pin_says_so_and_ends_the_request() {
    let h = harness().await;
    h.engine.add_pairing(PAIR_A, "roth", "192.0.2.60");
    h.engine.state.lock().unwrap().expected_pin = Some("1111".into());
    let e = h.host.pair_moonlight(PAIR_A, PIN, "x").await.unwrap_err();
    assert_eq!(e.code, Code::PairingFailed);
    assert_eq!(
        e.message,
        "Wrong code, or the device stopped waiting. Pair again on the device."
    );
    let s = h.engine.state.lock().unwrap();
    assert!(s.clients.is_empty());
    assert!(s.pairings.is_empty());
}

#[tokio::test]
async fn an_expired_request_says_so_and_sends_no_pin() {
    let h = harness().await;
    h.engine.add_pairing(PAIR_B, "roth", "192.0.2.60");
    let e = h.host.pair_moonlight(PAIR_A, PIN, "x").await.unwrap_err();
    assert_eq!(e.code, Code::NoPendingPairing);
    assert_eq!(e.message, "That request expired. Pair again on the device.");
    assert!(h.engine.state.lock().unwrap().pins.is_empty());
}

#[tokio::test]
async fn a_pin_that_isnt_four_digits_never_reaches_the_engine() {
    let h = harness().await;
    h.engine.add_pairing(PAIR_A, "roth", "192.0.2.60");
    for bad in ["", "123", "12345", "12a4", "١٢٣٤"] {
        let e = h.host.pair_moonlight(PAIR_A, bad, "x").await.unwrap_err();
        assert_eq!(e.code, Code::BadRequest, "{bad}");
        assert_eq!(e.message, "The code has 4 digits. Check it on the device.");
    }
    let long = "x".repeat(129);
    let e = h.host.pair_moonlight(PAIR_A, PIN, &long).await.unwrap_err();
    assert_eq!(e.message, "That name is too long. Use a shorter one.");
    let s = h.engine.state.lock().unwrap();
    assert!(s.pins.is_empty());
    assert_eq!(s.pairings.len(), 1);
}

#[tokio::test]
async fn cancel_ends_the_request_and_a_gone_one_is_fine() {
    let h = harness().await;
    h.engine.add_pairing(PAIR_A, "roth", "192.0.2.60");
    h.host.cancel_moonlight(PAIR_A).await.unwrap();
    assert!(h.host.moonlight_requests().await.waiting.is_empty());
    h.host.cancel_moonlight(PAIR_A).await.unwrap();
    let s = h.engine.state.lock().unwrap();
    assert_eq!(s.cancels, vec![PAIR_A.to_string(), PAIR_A.to_string()]);
}

#[tokio::test]
async fn a_refused_key_is_said_plainly() {
    let h = harness().await;
    h.engine.refuse_the_key();
    let r = h.host.moonlight_requests().await;
    assert!(r.problem.unwrap().contains("refused Pyrovision Host"));
}

#[tokio::test]
async fn an_engine_that_doesnt_answer_is_said_plainly() {
    let h = harness().await;
    h.engine.stop().await;
    let r = h.host.moonlight_requests().await;
    assert!(
        r.problem.as_deref().unwrap().contains("isn't answering"),
        "{r:?}"
    );
    let e = h.host.pair_moonlight(PAIR_A, PIN, "x").await.unwrap_err();
    assert!(e.message.contains("isn't answering"), "{}", e.message);
    let e = h.host.cancel_moonlight(PAIR_A).await.unwrap_err();
    assert!(e.message.contains("isn't answering"), "{}", e.message);
}

#[tokio::test]
async fn another_host_never_gets_the_key_or_the_pin() {
    let h = harness().await;
    h.engine.state.lock().unwrap().foreign = true;
    let r = h.host.moonlight_requests().await;
    assert!(r.problem.unwrap().contains("Another streaming program"));
    let e = h.host.pair_moonlight(PAIR_A, PIN, "x").await.unwrap_err();
    assert!(
        e.message.contains("Another streaming program"),
        "{}",
        e.message
    );
    assert!(h.host.cancel_moonlight(PAIR_A).await.is_err());
    let s = h.engine.state.lock().unwrap();
    assert!(
        s.foreign_requests
            .iter()
            .all(|(_, path, with_key)| !with_key && !path.contains("/api/pin")),
        "{:?}",
        s.foreign_requests
    );
}

#[tokio::test]
async fn nothing_asks_the_engine_until_the_window_does() {
    let h = harness().await;
    h.engine.add_pairing(PAIR_A, "roth", "192.0.2.60");
    // Status and source ticks, the window's state, with the window open and with it hidden
    let poller = tokio::spawn(h.host.clone().run());
    tokio::time::sleep(Duration::from_millis(500)).await;
    h.host.ui_state().await.unwrap();
    h.host.set_ui_visible(false);
    tokio::time::sleep(Duration::from_millis(700)).await;
    h.host.ui_state().await.unwrap();
    poller.abort();
    assert_eq!(pin_asks(&h), 0);

    // A window still polling while it's hidden gets nothing, and the engine isn't asked
    assert!(h.host.moonlight_requests().await.waiting.is_empty());
    assert_eq!(pin_asks(&h), 0);

    h.host.set_ui_visible(true);
    assert_eq!(h.host.moonlight_requests().await.waiting.len(), 1);
    assert_eq!(pin_asks(&h), 1);
}

#[tokio::test]
async fn the_pin_stays_out_of_the_log_and_the_errors() {
    let log = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "pv-pin-{}.log",
        pyrovision_host_core::store::random_uuid()
    ));
    pyrovision_host_core::hostlog::install_file(log.clone());
    pyrovision_host_core::hlog!("pyrovision: the log works");
    let h = harness().await;
    let shown = |e: &Error| {
        // What the window's commands do with an error
        e.log_detail("window");
        assert!(!without_ports(&format!("{e} {e:?}")).contains(PIN), "{e:?}");
    };

    // Wrong, expired, refused
    h.engine.add_pairing(PAIR_A, "roth", "192.0.2.60");
    h.engine.state.lock().unwrap().expected_pin = Some("1111".into());
    shown(&h.host.pair_moonlight(PAIR_A, PIN, "x").await.unwrap_err());
    shown(&h.host.pair_moonlight(PAIR_B, PIN, "x").await.unwrap_err());
    h.engine.add_pairing(PAIR_A, "roth", "192.0.2.60");
    h.engine.state.lock().unwrap().no_pin_api = true;
    shown(&h.host.pair_moonlight(PAIR_A, PIN, "x").await.unwrap_err());
    // Right
    {
        let mut s = h.engine.state.lock().unwrap();
        s.no_pin_api = false;
        s.expected_pin = None;
    }
    h.host.pair_moonlight(PAIR_A, PIN, "x").await.unwrap();
    // The engine isn't there
    h.engine.stop().await;
    shown(&h.host.pair_moonlight(PAIR_A, PIN, "x").await.unwrap_err());

    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("the log works"), "{text}");
    assert!(!without_ports(&text).contains(PIN), "{text}");
    assert_eq!(without_ports("a http://127.0.0.1:37391: b"), "a http://: b");

    // Should the engine's own log carry its request, the report's scrub takes the value out
    let scrubbed = pyrovision_host_core::diagnostics::scrub_secret_patterns(&format!(
        "POST /api/pin {{\"pairing_id\":\"{PAIR_A}\",\"pin\":\"{PIN}\",\"name\":\"x\"}}\n"
    ));
    assert!(!scrubbed.contains(PIN), "{scrubbed}");
}
