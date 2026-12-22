//! `pyrovision-headless`: Pyrovision Host without a desktop (the crate docs, lib.rs).
//!
//! - `serve [--bind ADDR] [--link-port PORT] [--no-mdns]` runs it until SIGTERM or SIGINT.
//!   `PYROVISION_ENGINE_CONTROL` names the engine's control file (required);
//!   `PYROVISION_SCREEN` (`1920x1080` or `1920x1080@60`) the screen's size for the TV's tile
//!   (optional).
//! - `pair list`, `pair approve <code>`, `pair approve --id <request_id>`, `pair deny <code>`,
//!   `pair deny --id <request_id>`, `link-identity reset` and `status` ask the running `serve`
//!   over its socket.
//!
//! Exit codes: 0 done, 1 refused or failed, 2 usage.

#[cfg(unix)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("serve") => serve(&args[1..]),
        Some("pair") => pyrovision_headless::pair_cli(&args[1..]),
        Some("link-identity") => pyrovision_headless::link_identity_cli(&args[1..]),
        Some("status") => pyrovision_headless::status_cli(&args[1..]),
        Some("--version") => {
            println!(
                "pyrovision-headless {} ({})",
                pyrovision_host_core::VERSION,
                pyrovision_host_core::COMMIT
            );
            0
        }
        _ => {
            eprintln!(
                "usage: pyrovision-headless serve [--bind ADDR] [--link-port PORT] [--no-mdns]\n\
                 \x20      pyrovision-headless pair list | approve <code> | approve --id <id> \
                 | deny <code> | deny --id <id>\n\
                 \x20      pyrovision-headless link-identity reset\n\
                 \x20      pyrovision-headless status"
            );
            2
        }
    };
    std::process::exit(code);
}

#[cfg(unix)]
fn serve(args: &[String]) -> i32 {
    use pyrovision_host_core::hlog;
    use pyrovision_host_core::host::HostOptions;
    use pyrovision_host_core::platform::headless::ExternalEngine;

    let opts = match pyrovision_headless::parse_serve(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("pyrovision-headless serve: {e}");
            return 2;
        }
    };
    let Some(engine) = ExternalEngine::from_env() else {
        eprintln!(
            "pyrovision-headless serve: set {} to the engine's control file",
            pyrovision_host_core::engine::CONTROL_ENV
        );
        return 2;
    };
    pyrovision_host_core::crash::install_panic_hook(pyrovision_host_core::store::state_dir());
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            hlog!("pyrovision: {e}");
            return 1;
        }
    };
    rt.block_on(async move {
        // First, before the start-up line: a TERM or INT from then on (pyrovision-container
        // stops both programs when the engine ends early) is a normal stop, also mid-start
        use tokio::signal::unix::{signal, SignalKind};
        let signals = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        );
        hlog!(
            "pyrovision: Pyrovision Host {} ({}), headless",
            pyrovision_host_core::VERSION,
            pyrovision_host_core::COMMIT
        );
        if !pyrovision_headless::settings_usable() {
            return 1;
        }
        let host = match pyrovision_headless::build_host(engine, HostOptions::default()) {
            Ok(h) => h,
            Err(e) => {
                hlog!("pyrovision: {e}");
                return 1;
            }
        };
        let socket = pyrovision_headless::socket_path();
        let stop = async {
            match signals {
                (Ok(mut term), Ok(mut int)) => {
                    tokio::select! {
                        _ = term.recv() => {}
                        _ = int.recv() => {}
                    }
                }
                _ => std::future::pending::<()>().await,
            }
            hlog!("pyrovision: stopping");
        };
        match pyrovision_headless::serve(host, opts, socket, stop).await {
            Ok(()) => 0,
            Err(e) => {
                hlog!("pyrovision: {e}");
                1
            }
        }
    })
}

#[cfg(not(unix))]
fn main() {
    eprintln!("pyrovision-headless runs on Linux only");
    std::process::exit(1);
}
