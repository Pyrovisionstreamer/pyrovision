//! `pv-release-verify`: the Host's own checks, for the sign box (`pv-sign`) to run on what it
//! is about to publish (design `release-json.md` section 11 item 4). Reads a local copy of the
//! `v2/` folder; no network.
//!
//! ```text
//! pv-release-verify roots <v2-dir> [<root-1-sha256>]
//! pv-release-verify release <v2-dir> <testers|public> <release.json> <release.json.sig> [<root-1-sha256>]
//! ```
//!
//! `roots` checks `root/1.json` (against the given SHA-256, else its own, which it prints) and
//! every later root in order under the N+1 rule, and prints K. `release` does that with root 1
//! pinned (the given SHA-256, else the one built in, [`ROOT_V1_SHA256`]; a placeholder pin is
//! refused), then checks the manifest against root K exactly as the Host does. Exit 0 when
//! everything passes. The checks are `release_root::{chain_from_dir, verify_release_dir}`
//! (tested there).

use pyrovision_host_core::release_manifest::Channel;
use pyrovision_host_core::release_root::{chain_from_dir, verify_release_dir, ROOT_V1_SHA256};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: pv-release-verify roots <v2-dir> [<root-1-sha256>]\n       \
     pv-release-verify release <v2-dir> <testers|public> <release.json> <release.json.sig> \
     [<root-1-sha256>]";

fn run(args: &[String]) -> Result<(), String> {
    match args {
        [cmd, dir, rest @ ..] if cmd == "roots" && rest.len() <= 1 => {
            let (chain, own) = chain_from_dir(Path::new(dir), rest.first().map(String::as_str))?;
            println!("root 1 sha256 {own}");
            println!("K {}", chain.k());
            Ok(())
        }
        [cmd, dir, ch, json, sig, pin @ ..] if cmd == "release" && pin.len() <= 1 => {
            let ch = match ch.as_str() {
                "testers" => Channel::Testers,
                "public" => Channel::Public,
                _ => return Err(USAGE.into()),
            };
            let (chain, v) = verify_release_dir(
                Path::new(dir),
                ch,
                Path::new(json),
                Path::new(sig),
                pin.first().map(String::as_str),
                ROOT_V1_SHA256,
            )?;
            let m = &v.manifest;
            println!("K {}", chain.k());
            println!(
                "ok {} {} versionCode {} root_version {} seq {} key {} sha256 {}",
                ch.as_str(),
                m.version,
                m.version_code,
                m.root_version,
                m.seq,
                v.key_id,
                v.sha256
            );
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
