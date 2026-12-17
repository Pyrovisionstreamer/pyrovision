//! Pyrovision Host without a desktop (`pyrovision-headless`): the link server for the TV, its
//! mDNS advertisement and pairing, next to an engine something else runs (a container,
//! docs/design/engine-container.md). Linux only. What it adds and leaves out is marked:
//!
//! - HACK-1: the engine is an [`ExternalEngine`] (core `platform/headless.rs`).
//! - HACK-3: the settings, state and socket go where `PYROVISION_CONFIG`, `XDG_STATE_HOME` and
//!   `PYROVISION_HOST_SOCKET` say (`pyrovision-container` points them under `/config`).
//! - HACK-5: no engine start, display hooks, engine screen sync, update checks, firewall
//!   check, diagnostics bundle or Start at login: the desktop Host's `main.rs` does those.
//! - HACK-6: the mDNS re-advertise loop is a copy of src-tauri `main.rs`'s.
//!
//! Pairing has no window: a TV's request is logged with its code, and the user approves it
//! on this PC with `pyrovision-headless pair approve <code>`, over the local socket (mode 0600,
//! in a directory only this user can open). Never over the network: the link has no approve
//! route.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
