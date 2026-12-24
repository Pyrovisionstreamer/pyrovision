//! The PIN gate (A1): a PIN the TV relays goes to the engine only for the pending Moonlight
//! pairing whose certificate is the one the device gave at link pairing. Anything else gets
//! `409 confirm_on_pc`. Against the mock engine.

mod common;

use common::*;
use pyrovision_host_core::engine::EnginePairing;
use pyrovision_host_core::host::{pick_pin_pairing, PinRefusalWhy};
use pyrovision_host_core::model::Event;
use pyrovision_host_core::store::PairedDevice;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::Duration;

const PAIR_A: &str = "0123456789abcdef0123456789abcdef";
const PAIR_B: &str = "fedcba9876543210fedcba9876543210";
const PAIR_C: &str = "00112233445566778899aabbccddeeff";

#[tokio::test]
async fn the_paired_tv_gets_its_pin_through_with_no_prompt() {
    let h = Harness::new().await;
    let token = h.pair_tv("tv").await;
    h.engine
        .add_pairing_with_cert(PAIR_A, "roth", "192.0.2.50", TV_CERT_SHA256); // new address
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(h.engine.state.lock().unwrap().pins.len(), 1);
    assert!(h.host.pin_refusals().is_empty());
}

#[tokio::test]
async fn a_stolen_token_with_its_own_pairing_gets_no_pin() {
    let h = Harness::new().await;
    let token = h.pair_tv("tv").await;
    // The attacker's own Moonlight pairs from the address the link sees (127.0.0.1).
    h.engine
        .add_pairing_with_cert(PAIR_A, "roth", "127.0.0.1", OTHER_CERT_SHA256);
    let r = h
        .post(
            &token,
            "/v1/moonlight/pin",
            json!({"pin": "1234", "client_cert_sha256": OTHER_CERT_SHA256, "moonlight_cert": OTHER_CERT}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "confirm_on_pc");
    let s = h.engine.state.lock().unwrap();
    assert!(s.pins.is_empty());
    assert!(s.cancels.is_empty());
    assert_eq!(s.pairings.len(), 1);
}

#[tokio::test]
async fn a_device_paired_without_a_cert_is_asked_on_the_pc() {
    let h = Harness::new().await;
    let token = h.pair("tv").await; // approved with no moonlight_cert
    h.engine
        .add_pairing_with_cert(PAIR_A, "roth", "192.0.2.50", TV_CERT_SHA256);
    let r = h
        .post(
            &token,
            "/v1/moonlight/pin",
            json!({"pin": "1234", "name": "Not me"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "confirm_on_pc");
    assert!(h.engine.state.lock().unwrap().pins.is_empty());
    let refused = h.host.pin_refusals();
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].pairing_id, PAIR_A);
    assert_eq!(refused[0].device_id, "tv");
    // The stored name, not the one the token holder sent: the PC prompt shows it
    assert_eq!(refused[0].device_name, "Living room Fire TV");
    assert_eq!(refused[0].why, PinRefusalWhy::NoStoredCert);
}

#[tokio::test]
async fn an_engine_without_fingerprints_is_asked_on_the_pc() {
    let h = Harness::new().await;
    let token = h.pair_tv("tv").await;
    h.engine.add_pairing(PAIR_A, "roth", "192.0.2.50"); // engine without 0260: no field
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "confirm_on_pc");
    assert!(h.engine.state.lock().unwrap().pins.is_empty());
    let refused = h.host.pin_refusals();
    assert_eq!(refused.len(), 1);
    // Not Mismatch: the pending pairing is most likely the TV's own, and the PC must not
    // tell the person to cancel it
    assert_eq!(refused[0].why, PinRefusalWhy::EngineNoFingerprint);
}

#[tokio::test]
async fn a_held_slot_is_freed_by_the_cards_cancel() {
    // One pending request at a time, as the engine (request_pairing_with_cert gives 429 as false)
    let h = Harness::new().await;
    let token = h.pair_tv("tv").await;
    assert!(h
        .engine
        .request_pairing_with_cert(PAIR_A, "roth", "192.0.2.77", OTHER_CERT_SHA256));
    assert!(!h
        .engine
        .request_pairing_with_cert(PAIR_B, "roth", "192.0.2.50", TV_CERT_SHA256));
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    assert!(h.engine.state.lock().unwrap().cancels.is_empty()); // the link cancels nothing
    h.host.cancel_moonlight(PAIR_A).await.unwrap(); // the person, on the card
    assert!(h
        .engine
        .request_pairing_with_cert(PAIR_B, "roth", "192.0.2.50", TV_CERT_SHA256));
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(h.engine.state.lock().unwrap().pins.len(), 1);
}

#[tokio::test]
async fn a_refusal_waits_for_the_deadline() {
    // The other client's request ends (expiry) during the wait and the TV's takes the slot
    let h = Harness::new().await;
    let token = h.pair_tv("tv").await;
    h.engine
        .add_pairing_with_cert(PAIR_A, "roth", "192.0.2.77", OTHER_CERT_SHA256);
    let engine = h.engine.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(250)).await; // inside the harness's 600 ms
        engine.state.lock().unwrap().pairings.clear();
        engine.add_pairing_with_cert(PAIR_B, "roth", "192.0.2.50", TV_CERT_SHA256);
    });
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(h.engine.state.lock().unwrap().pins.len(), 1);
    assert!(h.host.pin_refusals().is_empty());
}

#[tokio::test]
async fn a_repeated_refusal_replaces_its_entry() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine
        .add_pairing_with_cert(PAIR_A, "roth", "192.0.2.50", TV_CERT_SHA256);
    for _ in 0..2 {
        let r = h
            .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 409);
    }
    let refused = h.host.pin_refusals();
    assert_eq!(refused.len(), 1);
    // Not yet shown on the PC: the retry must not hide it
    assert!(!refused[0].announced);
}

#[tokio::test]
async fn an_older_pairing_with_another_cert_is_never_cancelled() {
    // Someone pairing by code on the PC, older than the TV's own pairing
    let h = Harness::new().await;
    let token = h.pair_tv("tv").await;
    h.engine
        .add_pairing_with_cert(PAIR_A, "roth", "192.0.2.77", OTHER_CERT_SHA256);
    h.engine
        .add_pairing_with_cert(PAIR_B, "roth", "192.0.2.50", TV_CERT_SHA256);
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let s = h.engine.state.lock().unwrap();
    assert_eq!(s.pins.len(), 1);
    assert_eq!(s.pins[0].0, PAIR_B);
    assert!(s.cancels.is_empty());
}

/// Refuses one relayed PIN (no stored certificate, so at once) for a new pending pairing.
async fn refuse_once(h: &Harness, token: &str, pairing_id: &str) {
    h.engine.state.lock().unwrap().pairings.clear();
    assert_eq!(
        request_then_relay(h, token, pairing_id, "192.0.2.50", TV_CERT_SHA256).await,
        409
    );
}

#[tokio::test]
async fn at_most_eight_refusals_are_kept() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let ids: Vec<String> = (0..9).map(|i| format!("{i:032x}")).collect();
    for id in &ids {
        refuse_once(&h, &token, id).await;
    }
    let kept: Vec<String> = h
        .host
        .pin_refusals()
        .into_iter()
        .map(|r| r.pairing_id)
        .collect();
    assert_eq!(kept, ids[1..]); // the oldest went
}

#[tokio::test]
async fn refusals_within_a_minute_raise_one_notice() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    let mut events = h.host.subscribe();
    refuse_once(&h, &token, PAIR_A).await;
    refuse_once(&h, &token, PAIR_B).await;
    let mut notices = 0;
    while let Ok(e) = events.try_recv() {
        notices += usize::from(e == Event::Pairing);
    }
    assert_eq!(notices, 1);
    let refused = h.host.pin_refusals();
    assert_eq!(refused.len(), 2);
    assert!(!refused[0].announced);
    assert!(refused[1].announced); // raised nothing
}

#[tokio::test]
async fn a_pin_that_goes_through_clears_the_devices_refusals() {
    let h = Harness::new().await;
    let token = h.pair_tv("tv").await;
    h.engine
        .add_pairing_with_cert(PAIR_A, "roth", "192.0.2.77", OTHER_CERT_SHA256);
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    assert_eq!(h.host.pin_refusals().len(), 1);
    // Another device's refusal stays: its card still needs the note
    let other = h.pair("tv2").await;
    refuse_once(&h, &other, PAIR_C).await;
    h.engine.state.lock().unwrap().pairings.clear();
    h.engine
        .add_pairing_with_cert(PAIR_B, "roth", "192.0.2.50", TV_CERT_SHA256);
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let left = h.host.pin_refusals();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].device_id, "tv2");
}

#[tokio::test]
async fn cancelling_a_pairing_clears_its_refusal() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    refuse_once(&h, &token, PAIR_A).await;
    refuse_once(&h, &token, PAIR_B).await;
    assert_eq!(h.host.pin_refusals().len(), 2);
    h.host.cancel_moonlight(PAIR_A).await.unwrap();
    let left = h.host.pin_refusals();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].pairing_id, PAIR_B);
}

/// The tray takes the pairing notification away on this event.
#[tokio::test]
async fn settling_a_refusal_says_so() {
    let h = Harness::new().await;
    let token = h.pair_tv("tv").await;
    let mut events = h.host.subscribe();
    let mut told = move || {
        let mut n = 0;
        while let Ok(e) = events.try_recv() {
            n += usize::from(e == Event::Pairing);
        }
        n
    };
    let refuse = |id: &'static str| {
        h.engine.state.lock().unwrap().pairings.clear();
        request_then_relay(&h, &token, id, "192.0.2.77", OTHER_CERT_SHA256)
    };

    // Cancelled on the card; a second cancel has nothing to settle
    assert_eq!(refuse(PAIR_A).await, 409);
    told();
    h.host.cancel_moonlight(PAIR_A).await.unwrap();
    assert_eq!(told(), 1, "cancel");
    let _ = h.host.cancel_moonlight(PAIR_A).await;
    assert_eq!(told(), 0, "nothing left to cancel");

    // The code typed on the PC
    assert_eq!(refuse(PAIR_B).await, 409);
    told();
    h.host.pair_moonlight(PAIR_B, "1234", "").await.unwrap();
    assert!(h.host.pin_refusals().is_empty());
    assert_eq!(told(), 1, "typed on the PC");

    // The TV's retry goes through
    assert_eq!(refuse(PAIR_C).await, 409);
    told();
    h.engine.state.lock().unwrap().pairings.clear();
    let retry = request_then_relay(&h, &token, PAIR_A, "192.0.2.50", TV_CERT_SHA256).await;
    assert_eq!(retry, 200);
    assert!(h.host.pin_refusals().is_empty());
    assert_eq!(told(), 1, "retry");
}

#[test]
fn pick_pin_pairing_never_matches_an_empty_fingerprint() {
    let p = |id: &str, fp: &str| EnginePairing {
        id: id.into(),
        name: "roth".into(),
        address: "192.0.2.5".into(),
        client_cert_sha256: fp.into(),
    };
    let list = vec![
        p("a", ""),
        p("b", TV_CERT_SHA256),
        p("c", OTHER_CERT_SHA256),
    ];
    let none = HashSet::new();
    assert!(pick_pin_pairing(&list, "", &none, true).is_none());
    assert_eq!(
        pick_pin_pairing(&list, TV_CERT_SHA256, &none, false)
            .unwrap()
            .id,
        "b"
    );
    let before: HashSet<String> = ["b".to_string()].into();
    assert!(pick_pin_pairing(&list, TV_CERT_SHA256, &before, false).is_none());
    assert_eq!(
        pick_pin_pairing(&list, TV_CERT_SHA256, &before, true)
            .unwrap()
            .id,
        "b"
    );
}

#[tokio::test]
async fn the_reason_comes_from_the_newest_pairing() {
    // Patch 0260 lists "" for a certificate it can't parse, so the reason is per entry
    for (fps, want) in [
        (["OTHER", ""], PinRefusalWhy::EngineNoFingerprint),
        (["", "OTHER"], PinRefusalWhy::Mismatch),
    ] {
        let h = Harness::new().await;
        let token = h.pair_tv("tv").await;
        for (id, fp) in [PAIR_A, PAIR_B].into_iter().zip(fps) {
            match fp {
                "" => h.engine.add_pairing(id, "roth", "192.0.2.77"),
                _ => h
                    .engine
                    .add_pairing_with_cert(id, "roth", "192.0.2.77", OTHER_CERT_SHA256),
            }
        }
        let r = h
            .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 409);
        let refused = h.host.pin_refusals();
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].pairing_id, PAIR_B);
        assert_eq!(refused[0].why, want, "{fps:?}");
    }
}

/// The device as the store keeps it: `DeviceView` shows no engine client.
fn device(h: &Harness, id: &str) -> PairedDevice {
    h.host
        .store()
        .get()
        .devices
        .into_iter()
        .find(|d| d.device_id == id)
        .unwrap()
}

#[tokio::test]
async fn a_refused_pin_shows_on_devices_with_the_device_that_sent_it() {
    let h = Harness::new().await;
    let token = h.pair("tv").await; // no certificate: always refused
    h.engine
        .add_pairing_with_cert(PAIR_A, "roth", "192.0.2.50", TV_CERT_SHA256);
    let _ = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    h.host.set_ui_visible(true); // as moonlight_pin.rs:30; the list is empty while hidden
    let w = h.host.moonlight_requests().await.waiting;
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].asked_by.as_deref(), Some("Living room Fire TV"));
    assert_eq!(
        h.host.take_pin_refusal_notice().as_deref(),
        Some("Living room Fire TV")
    );
    assert_eq!(h.host.take_pin_refusal_notice(), None);
    // a second refusal from the same device within 60 s: listed, no new notice
    h.engine
        .add_pairing_with_cert(PAIR_B, "roth", "192.0.2.51", TV_CERT_SHA256);
    let _ = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(h.host.pin_refusals().len(), 2);
    assert_eq!(h.host.take_pin_refusal_notice(), None);
    h.engine
        .state
        .lock()
        .unwrap()
        .pairings
        .retain(|p| p.id == PAIR_A);
    // the person types the code on the PC: it pairs under the device's own name and the
    // new engine client is noted for that device
    assert_eq!(
        h.host.pair_moonlight(PAIR_A, "1234", "").await.unwrap(),
        "Living room Fire TV"
    );
    assert!(device(&h, "tv").engine_client_uuid.is_some());
}

#[tokio::test]
async fn a_refused_pins_card_says_why_and_goes_once_paired() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    assert_eq!(
        request_then_relay(&h, &token, PAIR_A, "192.0.2.50", TV_CERT_SHA256).await,
        409
    );
    h.host.set_ui_visible(true);
    let w = h.host.moonlight_requests().await.waiting;
    assert_eq!(w[0].asked_by_why, Some(PinRefusalWhy::NoStoredCert));
    let v = serde_json::to_value(&w[0]).unwrap();
    assert_eq!(v["asked_by_why"], "no_stored_cert");
    h.host.pair_moonlight(PAIR_A, "1234", "").await.unwrap();
    // the device is paired now: nothing keeps asking for it
    assert!(h.host.pin_refusals().is_empty());
    h.engine
        .add_pairing_with_cert(PAIR_C, "roth", "192.0.2.52", OTHER_CERT_SHA256);
    let v = serde_json::to_value(&h.host.moonlight_requests().await.waiting[0]).unwrap();
    assert_eq!(v["asked_by"], Value::Null);
    assert_eq!(v["asked_by_why"], Value::Null);
}

#[tokio::test]
async fn one_notice_for_refusals_from_two_devices() {
    let h = Harness::new().await;
    let a = h.pair("tv").await;
    let b = h.pair("tv2").await;
    refuse_once(&h, &a, PAIR_A).await;
    refuse_once(&h, &b, PAIR_B).await;
    assert!(h.host.pin_refusals().iter().all(|r| !r.announced));
    assert!(h.host.take_pin_refusal_notice().is_some());
    // the window came up once, for the newest; the older must not raise it later
    assert_eq!(h.host.take_pin_refusal_notice(), None);
}

#[tokio::test]
async fn a_typed_code_under_another_name_notes_no_client() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    refuse_once(&h, &token, PAIR_A).await;
    assert_eq!(
        h.host
            .pair_moonlight(PAIR_A, "1234", "Kitchen")
            .await
            .unwrap(),
        "Kitchen"
    );
    assert!(device(&h, "tv").engine_client_uuid.is_none());
}

/// A refusal whose request is known not to be the device's, or whose owner is unknown: the
/// typed path neither takes the device's name nor files the client under it.
async fn typed_code_on_a_card_not_the_devices(h: &Harness) {
    h.host.set_ui_visible(true);
    let w = h.host.moonlight_requests().await.waiting;
    assert_eq!(w[0].asked_by.as_deref(), Some("Living room Fire TV"));
    let e = h
        .host
        .pair_moonlight(PAIR_A, "1234", "Living room Fire TV")
        .await
        .unwrap_err();
    assert_eq!(e.message, "A paired device has that name. Use another.");
    assert_eq!(
        h.host.pair_moonlight(PAIR_A, "1234", "").await.unwrap(),
        "Device"
    ); // "roth" is a stock name
    assert!(device(h, "tv").engine_client_uuid.is_none());
}

#[tokio::test]
async fn a_mismatch_card_is_not_the_devices() {
    let h = Harness::new().await;
    let token = h.pair_tv("tv").await;
    h.engine
        .add_pairing_with_cert(PAIR_A, "roth", "192.0.2.77", OTHER_CERT_SHA256);
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    assert_eq!(h.host.pin_refusals()[0].why, PinRefusalWhy::Mismatch);
    typed_code_on_a_card_not_the_devices(&h).await;
}

#[tokio::test]
async fn an_unknown_owners_card_is_not_the_devices() {
    let h = Harness::new().await;
    let token = h.pair_tv("tv").await;
    // engine without 0260: the TV's request has no fingerprint
    assert_eq!(
        request_then_relay(&h, &token, PAIR_A, "192.0.2.50", "").await,
        409
    );
    assert_eq!(
        h.host.pin_refusals()[0].why,
        PinRefusalWhy::EngineNoFingerprint
    );
    typed_code_on_a_card_not_the_devices(&h).await;
}

/// The device's next relayed PIN still needs the PC: no certificate is ever learned outside
/// `approve_pairing` (P-pin-gate.md, "No learning on first use").
async fn still_asks_on_the_pc(h: &Harness, token: &str, id: &str) {
    h.engine.state.lock().unwrap().pairings.clear();
    let pins = h.engine.state.lock().unwrap().pins.len();
    assert_eq!(
        request_then_relay(h, token, id, "192.0.2.50", TV_CERT_SHA256).await,
        409
    );
    assert_eq!(h.engine.state.lock().unwrap().pins.len(), pins);
}

#[tokio::test]
async fn a_code_typed_on_the_pc_teaches_no_cert() {
    let h = Harness::new().await;
    let token = h.pair("tv").await; // paired before v1.4, or the engine was reset
    assert_eq!(
        request_then_relay(&h, &token, PAIR_A, "192.0.2.50", TV_CERT_SHA256).await,
        409
    );
    assert_eq!(h.host.pin_refusals()[0].why, PinRefusalWhy::NoStoredCert);
    assert_eq!(
        h.host.pair_moonlight(PAIR_A, "1234", "").await.unwrap(),
        "Living room Fire TV"
    );
    assert_eq!(device(&h, "tv").client_cert_sha256, None);
    still_asks_on_the_pc(&h, &token, PAIR_B).await;
}

#[tokio::test]
async fn two_tvs_without_certs_teach_nothing() {
    // After an engine reset: TV B's request waits, B relays, then A relays against it too
    let h = Harness::new().await;
    let a = h.pair("tv").await;
    let b = h.pair("tv2").await;
    h.host
        .store()
        .update(|c| {
            let d = c.devices.iter_mut().find(|d| d.device_id == "tv2").unwrap();
            d.device_name = "Bedroom Fire TV".to_string();
        })
        .unwrap();
    h.engine
        .add_pairing_with_cert(PAIR_B, "roth", "192.0.2.51", TV_CERT_SHA256);
    for token in [&b, &a] {
        let r = h
            .post(token, "/v1/moonlight/pin", json!({"pin": "1234"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 409);
    }
    // both refusals stay: one device's doesn't hide another's
    assert_eq!(h.host.pin_refusals().len(), 2);
    // the card names no one (two devices without a certificate are asking); B's code typed
    assert_eq!(
        h.host.pair_moonlight(PAIR_B, "1234", "").await.unwrap(),
        "Device"
    );
    assert_eq!(device(&h, "tv").client_cert_sha256, None);
    assert_eq!(device(&h, "tv2").client_cert_sha256, None);
}

// ---------------------------------------------------------------- whose request

/// The TV's order (`MoonlightPairing.java` starts pairing, `MoonlightPinRelay` sends the PIN
/// 1.5 s later): its request waits on the engine when the relay comes. Returns the status.
async fn request_then_relay(
    h: &Harness,
    token: &str,
    id: &str,
    address: &str,
    sha256: &str,
) -> u16 {
    h.engine.add_pairing_with_cert(id, "roth", address, sha256);
    h.post(token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

/// Adds a pairing once the engine's waiting list was read `reads` more times (the relays'
/// first look), within 2 s.
async fn request_after_reads(
    engine: MockEngine,
    reads: u32,
    id: String,
    address: String,
    sha256: String,
) {
    let start = engine.state.lock().unwrap().pin_asks;
    for _ in 0..400 {
        if engine.state.lock().unwrap().pin_asks >= start + reads {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    engine.add_pairing_with_cert(&id, "roth", &address, &sha256);
}

/// The relay reaches the Host before the request reaches the engine (network delay): the
/// request appears during the relay's wait. Returns the relay's status.
async fn relay_then_request(
    h: &Harness,
    token: &str,
    id: &str,
    address: &str,
    sha256: &str,
) -> u16 {
    let add = tokio::spawn(request_after_reads(
        h.engine.clone(),
        1,
        id.to_string(),
        address.to_string(),
        sha256.to_string(),
    ));
    let r = h
        .post(token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    add.await.unwrap();
    r.status().as_u16()
}

fn rename(h: &Harness, id: &str, name: &str) {
    h.host
        .store()
        .update(|c| {
            let d = c.devices.iter_mut().find(|d| d.device_id == id).unwrap();
            d.device_name = name.to_string();
        })
        .unwrap();
}

fn clients(h: &Harness) -> Vec<String> {
    h.engine
        .state
        .lock()
        .unwrap()
        .clients
        .iter()
        .map(|c| c.uuid.clone())
        .collect()
}

/// The engine client a typed code added.
async fn pair_on_pc(h: &Harness, id: &str, name: &str) -> (String, String) {
    let before = clients(h);
    let got = h.host.pair_moonlight(id, "1234", name).await.unwrap();
    let new: Vec<String> = clients(h)
        .into_iter()
        .filter(|u| !before.contains(u))
        .collect();
    assert_eq!(new.len(), 1);
    (got, new[0].clone())
}

#[tokio::test]
async fn a_laptops_request_under_the_tvs_label_teaches_nothing() {
    // A laptop's Moonlight (no Host device) holds the engine's slot when a token for the old
    // TV relays (a real TV gets 409 from the engine first and sends nothing). The card names
    // the TV and the person's typed code files the laptop under it: the plan's design ("only
    // if you are pairing that device now"). No later relay passes because of it.
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine
        .add_pairing_with_cert(PAIR_B, "Surface laptop", "192.0.2.60", OTHER_CERT_SHA256);
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    h.host.set_ui_visible(true);
    let w = h.host.moonlight_requests().await.waiting;
    assert_eq!(w[0].asked_by.as_deref(), Some("Living room Fire TV"));
    let (name, _) = pair_on_pc(&h, PAIR_B, "").await;
    assert_eq!(name, "Living room Fire TV");
    assert_eq!(device(&h, "tv").client_cert_sha256, None);
    still_asks_on_the_pc(&h, &token, PAIR_C).await;
}

#[tokio::test]
async fn a_relay_before_its_request_names_the_device_too() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    assert_eq!(
        relay_then_request(&h, &token, PAIR_A, "192.0.2.50", TV_CERT_SHA256).await,
        409
    );
    h.host.set_ui_visible(true);
    let w = h.host.moonlight_requests().await.waiting;
    assert_eq!(w[0].asked_by.as_deref(), Some("Living room Fire TV"));
}

#[tokio::test]
async fn a_typed_code_never_replaces_a_listed_client() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    h.engine.state.lock().unwrap().clients.push(MockClient {
        uuid: "OLD-TV".into(),
        name: "Living room Fire TV".into(),
        cert: TV_CERT.into(),
        perm: PERM_DEFAULT,
    });
    h.host
        .store()
        .update(|c| c.devices[0].engine_client_uuid = Some("OLD-TV".into()))
        .unwrap();
    // even when the card names the device
    assert_eq!(
        request_then_relay(&h, &token, PAIR_A, "192.0.2.50", TV_CERT_SHA256).await,
        409
    );
    let (name, client) = pair_on_pc(&h, PAIR_A, "").await;
    assert_eq!(name, "Living room Fire TV");
    assert_eq!(
        device(&h, "tv").engine_client_uuid.as_deref(),
        Some("OLD-TV")
    );
    // the new pairing stays in sight, under "paired with a code"
    let code: Vec<String> = h
        .host
        .code_devices()
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.uuid)
        .collect();
    assert_eq!(code, vec![client]);
    h.host.unpair("tv").await.unwrap();
    assert_eq!(
        h.engine.state.lock().unwrap().unpairs,
        vec!["OLD-TV".to_string()]
    );
}

#[tokio::test]
async fn a_request_waiting_before_both_relays_links_nothing() {
    // After an engine reset: B's request waits, B and then A relay against it
    let h = Harness::new().await;
    let a = h.pair("tv").await;
    let b = h.pair("tv2").await;
    rename(&h, "tv2", "Bedroom Fire TV");
    h.engine
        .add_pairing_with_cert(PAIR_B, "roth", "192.0.2.51", TV_CERT_SHA256);
    for token in [&b, &a] {
        let r = h
            .post(token, "/v1/moonlight/pin", json!({"pin": "1234"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 409);
    }
    let (name, client) = pair_on_pc(&h, PAIR_B, "").await;
    assert_eq!(name, "Device");
    assert_eq!(device(&h, "tv").engine_client_uuid, None);
    assert_eq!(device(&h, "tv2").engine_client_uuid, None);
    let code: Vec<String> = h
        .host
        .code_devices()
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.uuid)
        .collect();
    assert_eq!(code, vec![client]);
    h.host.unpair("tv").await.unwrap();
    assert!(h.engine.state.lock().unwrap().unpairs.is_empty());
}

#[tokio::test]
async fn a_crossed_relay_vouches_for_no_one() {
    // B's request waits and B relays; A relays while it waits. A asking at the same time
    // keeps the PC from naming either
    let h = Harness::new().await;
    let a = h.pair("tv").await;
    let b = h.pair("tv2").await;
    rename(&h, "tv2", "Bedroom Fire TV");
    assert_eq!(
        request_then_relay(&h, &b, PAIR_B, "192.0.2.51", TV_CERT_SHA256).await,
        409
    );
    let r = h
        .post(&a, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    h.host.set_ui_visible(true);
    let w = h.host.moonlight_requests().await.waiting;
    assert_eq!(w[0].asked_by, None);
    let (name, client) = pair_on_pc(&h, PAIR_B, "").await;
    assert_eq!(name, "Device");
    for d in ["tv", "tv2"] {
        assert_eq!(device(&h, d).engine_client_uuid, None);
        assert_eq!(device(&h, d).client_cert_sha256, None);
    }
    let code: Vec<String> = h
        .host
        .code_devices()
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.uuid)
        .collect();
    assert_eq!(code, vec![client]);
}

#[tokio::test]
async fn two_relays_for_one_request_vouch_for_no_one() {
    // Both old TVs relay before the request appears: either could own it
    let h = Harness::new().await;
    let a = h.pair("tv").await;
    let b = h.pair("tv2").await;
    rename(&h, "tv2", "Bedroom Fire TV");
    let add = request_after_reads(
        h.engine.clone(),
        2,
        PAIR_B.to_string(),
        "192.0.2.51".to_string(),
        TV_CERT_SHA256.to_string(),
    );
    let (ra, rb, ()) = tokio::join!(
        h.post(&a, "/v1/moonlight/pin", json!({"pin": "1234"}))
            .send(),
        h.post(&b, "/v1/moonlight/pin", json!({"pin": "1234"}))
            .send(),
        add
    );
    assert_eq!(ra.unwrap().status(), 409);
    assert_eq!(rb.unwrap().status(), 409);
    h.host.set_ui_visible(true);
    let w = h.host.moonlight_requests().await.waiting;
    assert_ne!(w[0].asked_by_why, Some(PinRefusalWhy::NoStoredCert));
    let (name, _) = pair_on_pc(&h, PAIR_B, "").await;
    assert_eq!(name, "Device");
    for d in ["tv", "tv2"] {
        assert_eq!(device(&h, d).engine_client_uuid, None);
        assert_eq!(device(&h, d).client_cert_sha256, None);
    }
}

#[tokio::test]
async fn two_old_tvs_after_a_reset_forget_only_their_own() {
    // Both paired before v1.4; the engine was reset, so their noted clients are gone
    let h = Harness::new().await;
    let a = h.pair("tv").await;
    let b = h.pair("tv2").await;
    rename(&h, "tv2", "Bedroom Fire TV");
    h.host
        .store()
        .update(|c| {
            for d in c.devices.iter_mut() {
                d.engine_client_uuid = Some(format!("DEAD-{}", d.device_id));
            }
        })
        .unwrap();
    assert_eq!(
        request_then_relay(&h, &a, PAIR_A, "192.0.2.50", TV_CERT_SHA256).await,
        409
    );
    let (name, a_client) = pair_on_pc(&h, PAIR_A, "").await;
    assert_eq!(name, "Living room Fire TV");
    h.engine.state.lock().unwrap().pairings.clear();
    assert_eq!(
        request_then_relay(&h, &b, PAIR_B, "192.0.2.51", OTHER_CERT_SHA256).await,
        409
    );
    let (name, b_client) = pair_on_pc(&h, PAIR_B, "").await;
    assert_eq!(name, "Bedroom Fire TV");
    assert_eq!(
        device(&h, "tv").engine_client_uuid.as_deref(),
        Some(a_client.as_str())
    );
    assert_eq!(
        device(&h, "tv2").engine_client_uuid.as_deref(),
        Some(b_client.as_str())
    );
    assert_eq!(device(&h, "tv").client_cert_sha256, None);
    assert_eq!(device(&h, "tv2").client_cert_sha256, None);
    h.host.unpair("tv").await.unwrap();
    assert_eq!(h.engine.state.lock().unwrap().unpairs, vec![a_client]);
    h.host.unpair("tv2").await.unwrap();
    assert_eq!(
        h.engine.state.lock().unwrap().unpairs.last(),
        Some(&b_client)
    );
}

#[tokio::test]
async fn a_listing_without_a_fingerprint_is_not_vouched_for() {
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    assert_eq!(
        request_then_relay(&h, &token, PAIR_A, "192.0.2.50", "").await,
        409
    );
    assert_eq!(
        h.host.pin_refusals()[0].why,
        PinRefusalWhy::EngineNoFingerprint
    );
    typed_code_on_a_card_not_the_devices(&h).await;
    assert_eq!(device(&h, "tv").client_cert_sha256, None);
}

#[tokio::test]
async fn a_retry_keeps_the_card_on_its_device() {
    // The TV relays again for the request it made
    let h = Harness::new().await;
    let token = h.pair("tv").await;
    assert_eq!(
        request_then_relay(&h, &token, PAIR_A, "192.0.2.50", TV_CERT_SHA256).await,
        409
    );
    let r = h
        .post(&token, "/v1/moonlight/pin", json!({"pin": "1234"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);
    h.host.set_ui_visible(true);
    let w = h.host.moonlight_requests().await.waiting;
    assert_eq!(w[0].asked_by.as_deref(), Some("Living room Fire TV"));
    assert_eq!(w[0].asked_by_why, Some(PinRefusalWhy::NoStoredCert));
}
