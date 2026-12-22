//! The update button of a staging build, in the Windows test VM (test only, never shipped).
//! Copied to `C:\Program Files\Pyrovision\pyrovision.exe`. Everything is the product's code
//! with the staging pins (`tools/dev/staging-app/build.sh`), live origins included.
//!
//! - `check`: what the button offers.
//! - `install`: check, then the Install button's own work for the version offered.
//! - `--admin <verb>`: the two elevated steps, as the product's program runs them.

#[cfg(not(windows))]
fn main() {
    eprintln!("staging_update_win: Windows only");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(if a.first().map(String::as_str) == Some("--admin") {
        elevated(&a[1..])
    } else {
        button(a.first().map(String::as_str) == Some("install"))
    });
}

#[cfg(windows)]
fn button(install: bool) -> i32 {
    let state = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("state")));
    let Some(b) = pyrovision_host_core::release_update::default_button(state) else {
        println!("no button");
        return 1;
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let Some(offer) = rt.block_on(b.check()) else {
        println!("offered nothing");
        return 0;
    };
    println!("offered {} ({})", offer.version, offer.version_code);
    if install {
        let o = rt.block_on(b.install(offer.version_code));
        println!(
            "outcome {o:?} installed={} message=\"{}\"",
            o.installed(),
            o.message()
        );
    }
    0
}

#[cfg(windows)]
fn elevated(a: &[String]) -> i32 {
    use pyrovision_host_core::platform::admin::{self, Verb};
    use pyrovision_host_core::release_install::win;
    use pyrovision_host_core::release_update::{exit, Production};
    match admin::parse(a) {
        Ok(Verb::UpdateInstall { version_code }) => {
            log_stderr("install");
            win::update_install(version_code)
        }
        Ok(Verb::UpdateWait { version_code }) => {
            log_stderr("wait");
            if !win::waiter_trusted() {
                eprintln!("update-wait: not a trusted copy");
                return exit::REFUSED;
            }
            let c = win::update_wait(&Production, version_code);
            eprintln!("update-wait exit 0x{c:08x}");
            c
        }
        _ => exit::REFUSED,
    }
}

/// An elevated run has its own console, so its stderr goes to a file.
#[cfg(windows)]
fn log_stderr(verb: &str) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE};
    let p = format!(r"C:\pv\live\out\admin-{verb}-{}.log", std::process::id());
    if let Ok(f) = std::fs::File::create(p) {
        // SAFETY: a valid file handle, leaked on purpose for the life of the process
        unsafe {
            let _ = SetStdHandle(STD_ERROR_HANDLE, HANDLE(f.as_raw_handle()));
        }
        std::mem::forget(f);
    }
}
