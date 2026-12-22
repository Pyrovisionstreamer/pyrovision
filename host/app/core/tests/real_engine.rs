//! Checks against a real Pyrovision Engine, normally the test instance from
//! engine/scripts/test-instance.sh. Ignored by default:
//!
//!   PYROVISION_ENGINE_CONTROL=$PWD/../../engine/work/test-instance/pyrovision-control.json \
//!   cargo test -p pyrovision-host-core --test real_engine -- --ignored
//!
//! `switch_while_streaming` also needs a client streaming from the engine; it is skipped
//! when nothing is streaming.

use pyrovision_host_core::engine::{EngineClient, CONTROL_ENV};
use std::time::Duration;

fn client() -> EngineClient {
    let path = std::env::var(CONTROL_ENV).expect("set PYROVISION_ENGINE_CONTROL");
    EngineClient::at(path).unwrap()
}

#[tokio::test]
#[ignore]
async fn reads() {
    let engine = client();
    let displays = engine.displays().await.unwrap();
    println!("displays: {displays:?}");
    assert!(!displays.is_empty());
    let session = engine.session().await.unwrap();
    println!("session: {session:?}");
    let stats = engine.stats().await.unwrap();
    println!("stats: {stats:?}");
    assert_eq!(stats.window_ms, 5000);
    let apps = engine.apps().await.unwrap();
    println!("apps: {apps:?}");
    assert!(apps.iter().any(|a| a.name == "Desktop"));
    let config = engine.config().await.unwrap();
    println!("version: {:?}", config.get("version"));
    assert!(engine.logs().await.unwrap().contains("config:"));
    // Single pairing (link v1.1) needs the pending-pairings list; usually empty.
    let pairings = engine.pending_pairings().await.unwrap();
    println!("pending pairings: {pairings:?}");
    assert!(pairings.iter().all(|p| p.id.len() == 32));
}

#[tokio::test]
#[ignore]
async fn switch_while_streaming() {
    let engine = client();
    if !engine.session().await.unwrap().streaming() {
        eprintln!("nothing is streaming; skipped");
        return;
    }
    let displays = engine.displays().await.unwrap();
    let start = engine.session().await.unwrap().display.unwrap();
    for target in displays
        .iter()
        .map(|d| d.name.clone())
        .chain([start.clone()])
    {
        engine.switch_display(&target).await.unwrap();
        tokio::time::sleep(Duration::from_secs(3)).await;
        let session = engine.session().await.unwrap();
        let stats = engine.stats().await.unwrap();
        println!(
            "switched to {target}: now {:?}, {} frames in window, host {:?}",
            session.display, stats.frames, stats.host_latency_ms
        );
        assert_eq!(session.display.as_deref(), Some(target.as_str()));
        assert!(stats.frames > 0);
    }
    assert!(engine.switch_display("NOPE-9").await.is_err());
}

/// Single pairing against the real engine: a client must be waiting in Moonlight pairing
/// with `PYROVISION_TEST_PIN`, e.g. `moonlight pair 127.0.0.1:48989 --pin 4821`.
#[tokio::test]
#[ignore]
async fn pin_relay() {
    let engine = client();
    let pin = std::env::var("PYROVISION_TEST_PIN").expect("set PYROVISION_TEST_PIN");
    let mut pending = Vec::new();
    for _ in 0..60 {
        pending = engine.pending_pairings().await.unwrap();
        if !pending.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    println!("pending pairings: {pending:?}");
    let pairing = pending.last().expect("no pending pairing within 30 s");
    assert_eq!(pairing.id.len(), 32);
    // Patch 0260: the Host matches the relayed PIN on this (the PIN gate)
    assert_eq!(pairing.client_cert_sha256.len(), 64);
    let paired = engine
        .submit_pin(&pairing.id, &pin, "PC loopback test")
        .await
        .unwrap();
    assert!(paired, "engine rejected the PIN");
}

/// One pairing (engine patch 0013): read the engine identity, register a client
/// certificate without a PIN, re-register it (same record, new name), refuse garbage,
/// unpair it, register it again. `PYROVISION_TEST_CLIENT_CERT` is a PEM file, e.g. the
/// identity made by `engine/scripts/test-loopback.sh register`.
#[tokio::test]
#[ignore]
async fn one_pairing() {
    let engine = client();
    let path =
        std::env::var("PYROVISION_TEST_CLIENT_CERT").expect("set PYROVISION_TEST_CLIENT_CERT");
    let cert = std::fs::read_to_string(path).unwrap();
    let id = engine.identity().await.unwrap();
    println!(
        "identity: uniqueid={} http={} https={}",
        id.uniqueid, id.http_port, id.https_port
    );
    assert!(id.server_cert.starts_with("-----BEGIN CERTIFICATE-----"));
    let first = engine
        .register_client("Real engine test", &cert)
        .await
        .unwrap();
    println!("registered: {first:?}");
    let again = engine
        .register_client("Real engine test (renamed)", &cert)
        .await
        .unwrap();
    assert_eq!(again.uuid, first.uuid);
    assert!(!again.created);
    assert_eq!(again.name, "Real engine test [renamed]");
    assert_eq!(again.perm, first.perm);
    let clients = engine.clients().await.unwrap();
    assert_eq!(clients.iter().filter(|c| c.uuid == first.uuid).count(), 1);
    assert!(engine.register_client("x", "not a cert").await.is_err());
    assert!(engine.unpair_client(&first.uuid).await.unwrap());
    assert!(!engine
        .clients()
        .await
        .unwrap()
        .iter()
        .any(|c| c.uuid == first.uuid));
    let back = engine
        .register_client("Real engine test", &cert)
        .await
        .unwrap();
    assert!(back.created);
    println!("registered again: {back:?}");
}
