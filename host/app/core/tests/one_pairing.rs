//! One pairing (link API v1.4): approving a TV in the Host
//! registers its Moonlight certificate with the engine and hands the TV the engine's
//! identity; forgetting the TV removes it again. Against the mock engine.

mod common;

use common::*;
use pyrovision_host_core::store::PairedDevice;
use serde_json::Value;

fn engine_client_uuid(h: &Harness, device_id: &str) -> Option<String> {
    h.host
        .store()
        .get()
        .devices
        .iter()
        .find(|d| d.device_id == device_id)
        .and_then(|d| d.engine_client_uuid.clone())
}

#[tokio::test]
async fn approval_registers_the_tv_and_returns_the_engine_identity() {
    let h = Harness::new().await;
    let p = h.pair_with("tv-1", Some(TV_CERT)).await;
    assert_eq!(p["token"].as_str().unwrap().len(), 64);
    let engine = &p["engine"];
    assert_eq!(engine["uniqueid"], ENGINE_UNIQUEID);
    assert_eq!(engine["server_cert"], ENGINE_CERT);
    assert_eq!(engine["http_port"], 47989);
    assert_eq!(engine["https_port"], 47984);

    let clients = h.engine.state.lock().unwrap().clients.clone();
    assert_eq!(clients.len(), 1);
    assert_eq!(clients[0].name, "Living room Fire TV");
    assert_eq!(clients[0].cert, TV_CERT.trim());
    assert_eq!(clients[0].perm, PERM_DEFAULT);
    assert_eq!(
        engine_client_uuid(&h, "tv-1"),
        Some(clients[0].uuid.clone())
    );
}

#[tokio::test]
async fn re_pairing_the_same_tv_reuses_its_engine_client() {
    let h = Harness::new().await;
    h.pair_with("tv-1", Some(TV_CERT)).await;
    let first = engine_client_uuid(&h, "tv-1").unwrap();
    let p = h.pair_with("tv-1", Some(TV_CERT)).await;
    assert_eq!(p["engine"]["uniqueid"], ENGINE_UNIQUEID);
    assert_eq!(h.engine.state.lock().unwrap().clients.len(), 1);
    assert_eq!(engine_client_uuid(&h, "tv-1"), Some(first));
    assert_eq!(h.host.store().get().devices.len(), 1);
}

#[tokio::test]
async fn forgetting_the_tv_removes_its_certificate_from_the_engine() {
    let h = Harness::new().await;
    let token = h.pair_with("tv-1", Some(TV_CERT)).await["token"]
        .as_str()
        .unwrap()
        .to_string();
    let uuid = engine_client_uuid(&h, "tv-1").unwrap();
    h.host.unpair("tv-1").await.unwrap();
    {
        let s = h.engine.state.lock().unwrap();
        assert_eq!(s.unpairs, vec![uuid]);
        assert!(s.clients.is_empty());
    }
    let r = h.get(&token, "/v1/status").send().await.unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn a_shared_engine_client_stays_while_another_device_uses_it() {
    let h = Harness::new().await;
    // Two link records with the same stream certificate (the same Moonlight identity)
    h.pair_with("tv-a", Some(TV_CERT)).await;
    h.pair_with("tv-b", Some(TV_CERT)).await;
    assert_eq!(
        engine_client_uuid(&h, "tv-a"),
        engine_client_uuid(&h, "tv-b")
    );
    h.host.unpair("tv-a").await.unwrap();
    assert!(h.engine.state.lock().unwrap().unpairs.is_empty());
    h.host.unpair("tv-b").await.unwrap();
    assert_eq!(h.engine.state.lock().unwrap().unpairs.len(), 1);
}

#[tokio::test]
async fn unpair_succeeds_when_the_engine_is_unreachable() {
    let h = Harness::new().await;
    let token = h.pair_with("tv-1", Some(TV_CERT)).await["token"]
        .as_str()
        .unwrap()
        .to_string();
    // The engine now refuses the Host's key
    h.engine.refuse_the_key();
    h.host.unpair("tv-1").await.unwrap();
    assert!(h.host.store().get().devices.is_empty());
    assert_eq!(h.engine.state.lock().unwrap().clients.len(), 1);
    let r = h.get(&token, "/v1/status").send().await.unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn an_engine_without_the_api_falls_back_to_the_pin() {
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().no_pyrovision_api = true;
    let p = h.pair_with("tv-1", Some(TV_CERT)).await;
    assert!(p["token"].is_string());
    assert!(p.as_object().unwrap().contains_key("engine"));
    assert!(p["engine"].is_null());
    assert_eq!(engine_client_uuid(&h, "tv-1"), None);
    // ... and the PIN relay is still there for it (v1.1)
    h.engine.state.lock().unwrap().no_pyrovision_api = false;
    h.host.unpair("tv-1").await.unwrap();
    assert!(h.engine.state.lock().unwrap().unpairs.is_empty());
}

#[tokio::test]
async fn forgetting_a_tv_known_by_name_removes_its_client_and_name() {
    // Paired through the PIN fallback: no engine client noted, the Host knows its by name
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().no_pyrovision_api = true;
    h.pair_with("tv-1", Some(TV_CERT)).await;
    h.engine.state.lock().unwrap().no_pyrovision_api = false;
    assert_eq!(engine_client_uuid(&h, "tv-1"), None);
    let client = |uuid: &str, name: &str| MockClient {
        uuid: uuid.into(),
        name: name.into(),
        cert: TV_CERT.trim().into(),
        perm: PERM_DEFAULT,
    };
    {
        let mut s = h.engine.state.lock().unwrap();
        s.clients.push(client("PIN-PAIRED", "Living room Fire TV"));
        s.clients.push(client("KITCHEN", "Kitchen"));
    }
    h.host.unpair("tv-1").await.unwrap();
    let s = h.engine.state.lock().unwrap();
    assert_eq!(s.unpairs, vec!["PIN-PAIRED".to_string()]);
    // Pairing again gets the device's own name, not one kept from before
    assert_eq!(
        s.clients
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["Kitchen"]
    );
}

#[tokio::test]
async fn forgetting_a_tv_known_by_a_shared_name_removes_no_client() {
    // Two engine clients with the TV's name (one could be a phone paired with a code under it):
    // the name can't tell which is the TV's, so neither goes
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().no_pyrovision_api = true;
    h.pair_with("tv-1", Some(TV_CERT)).await;
    h.engine.state.lock().unwrap().no_pyrovision_api = false;
    {
        let mut s = h.engine.state.lock().unwrap();
        for uuid in ["PIN-PAIRED", "PHONE"] {
            s.clients.push(MockClient {
                uuid: uuid.into(),
                name: "Living room Fire TV".into(),
                cert: TV_CERT.trim().into(),
                perm: PERM_DEFAULT,
            });
        }
    }
    h.host.unpair("tv-1").await.unwrap();
    let s = h.engine.state.lock().unwrap();
    assert!(s.unpairs.is_empty());
    assert_eq!(s.clients.len(), 2);
}

#[tokio::test]
async fn a_failed_registration_still_pairs_the_link() {
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().register_fails = true;
    let p = h.pair_with("tv-1", Some(TV_CERT)).await;
    assert!(p["engine"].is_null());
    assert_eq!(engine_client_uuid(&h, "tv-1"), None);
}

#[tokio::test]
async fn a_tv_without_a_certificate_registers_nothing() {
    // A v1.3 TV: the request has no moonlight_cert
    let h = Harness::new().await;
    let p = h.pair_with("tv-1", None).await;
    assert!(p["engine"].is_null());
    assert!(h.engine.state.lock().unwrap().clients.is_empty());
}

#[tokio::test]
async fn a_re_pair_that_falls_back_keeps_the_engine_client() {
    let h = Harness::new().await;
    h.pair_with("tv-1", Some(TV_CERT)).await;
    let uuid = engine_client_uuid(&h, "tv-1");
    h.engine.state.lock().unwrap().register_fails = true;
    let p = h.pair_with("tv-1", Some(TV_CERT)).await;
    assert!(p["engine"].is_null());
    assert_eq!(engine_client_uuid(&h, "tv-1"), uuid);
}

#[tokio::test]
async fn a_second_tv_gets_the_engine_default_permissions() {
    let h = Harness::new().await;
    h.pair_with("tv-1", Some(TV_CERT)).await;
    let other = TV_CERT.replace("VFYgQ0VSVA==", "T1RIRVI=");
    let p = h.pair_with("tv-2", Some(&other)).await;
    // The same as the first device, and as a PIN pairing gives
    assert_eq!(p["engine"]["uniqueid"], ENGINE_UNIQUEID);
    let clients = h.engine.state.lock().unwrap().clients.clone();
    assert_eq!(clients.len(), 2);
    assert_eq!(clients[1].perm, PERM_DEFAULT);
}

#[tokio::test]
async fn bad_certificates_are_refused_at_the_request() {
    let h = Harness::new().await;
    let r = h
        .http
        .post(format!("{}/v1/pair/request", h.link))
        .json(&serde_json::json!({"device_id": "tv-1", "device_name": "TV", "moonlight_cert": "not a cert"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["error"], "bad_request");
}

#[tokio::test]
async fn a_request_denied_while_the_engine_answers_is_not_approved() {
    let h = Harness::new().await;
    let r: Value = h
        .http
        .post(format!("{}/v1/pair/request", h.link))
        .json(&serde_json::json!({"device_id": "tv-1", "device_name": "TV", "moonlight_cert": TV_CERT}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = r["request_id"].as_str().unwrap().to_string();
    h.host.deny_pairing(&id).unwrap();
    assert!(h.host.approve_pairing(&id).await.is_err());
    // Nothing was registered for a request that could not be approved any more
    assert!(h.engine.state.lock().unwrap().clients.is_empty());
}

/// The device as the store keeps it: `DeviceView` shows no fingerprint.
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
async fn approval_keeps_the_tvs_certificate_fingerprint() {
    let h = Harness::new().await;
    h.pair_with("tv-1", Some(TV_CERT)).await;
    assert_eq!(
        device(&h, "tv-1").client_cert_sha256.as_deref(),
        Some(TV_CERT_SHA256)
    );
}

/// A failed registration is when the TV relays its PIN, so the fingerprint is kept then too.
#[tokio::test]
async fn a_failed_registration_still_keeps_the_fingerprint() {
    let h = Harness::new().await;
    h.engine.state.lock().unwrap().register_fails = true;
    h.pair_with("tv-1", Some(TV_CERT)).await;
    assert_eq!(
        device(&h, "tv-1").client_cert_sha256.as_deref(),
        Some(TV_CERT_SHA256)
    );
}

#[tokio::test]
async fn a_re_pair_without_a_cert_keeps_the_fingerprint() {
    let h = Harness::new().await;
    h.pair_with("tv-1", Some(TV_CERT)).await;
    h.pair_with("tv-1", None).await;
    assert_eq!(
        device(&h, "tv-1").client_cert_sha256.as_deref(),
        Some(TV_CERT_SHA256)
    );
    // The person approved a new code: the new certificate replaces the old one
    h.pair_with("tv-1", Some(OTHER_CERT)).await;
    assert_eq!(
        device(&h, "tv-1").client_cert_sha256.as_deref(),
        Some(OTHER_CERT_SHA256)
    );
}
