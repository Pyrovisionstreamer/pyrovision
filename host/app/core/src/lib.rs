//! Pyrovision Host backend, shared by the Tauri app and the tests.
//!
//! - [`platform`]: OS traits (outputs, windows, thumbnails, power, engine, firewall,
//!   autostart) with Linux/Hyprland, Windows and fake implementations.
//! - [`engine`]: client for the Pyrovision Engine (patched Sunshine) API.
//! - [`host`]: the sources service, switching, status, pairing, settings, health.
//! - [`link`]: the Pyrovision link HTTP + WebSocket server for the TV.
//! - [`updates`]: local package updates through the root auto-installer.
//! - [`pkgver`]: the package managers a Linux install can come from, and their version orders.
//! - [`release_sig`]: the OpenSSH (FIDO) release signature check for Host M; not used yet.
//! - [`release_root`], [`release_manifest`], [`release_client`]: Host M's update client (root
//!   chain, `release.json`, two origins and two channels, `update-state.json`); not used yet.
//! - [`update_check`]: the automatic update check (GET of a public manifest and its minisign signature).
//! - [`session_log`], [`crash`], [`diagnostics`], [`report`]: local records for testers
//!   (`sessions.jsonl`, crash files) and the `--diagnostics` bundle; nothing is sent.

pub mod apps;
pub mod crash;
pub mod diagnostics;
pub mod engine;
pub mod error;
pub mod gpu;
pub mod health;
pub mod host;
pub mod hostlog;
pub mod launch;
pub mod leftovers;
pub mod link;
pub mod link_identity;
pub mod link_tls;
pub mod mdns;
pub mod model;
pub mod names;
pub mod net;
pub mod pairing;
pub mod picker;
pub mod pkgver;
pub mod platform;
pub mod release_client;
pub mod release_install;
pub mod release_manifest;
pub mod release_root;
pub mod release_sig;
pub mod release_update;
pub mod report;
pub mod session_log;
pub mod store;
pub mod thumb;
pub mod update_check;
pub mod updates;
pub mod util;
pub mod vdisplay;

pub use error::{Error, Result};
pub use host::{Host, HostOptions, QuitStop};

/// This Host's version and the git commit it was built from (`core/build.rs`; "unknown"
/// for a build outside git without `PYROVISION_COMMIT`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const COMMIT: &str = env!("PYROVISION_HOST_COMMIT");
