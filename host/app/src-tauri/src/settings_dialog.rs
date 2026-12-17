//! Linux: a `host.json` that is there but doesn't read (cut short by a crash or a full
//! disk) is fixed before the Host starts, instead of exiting with only a log line. The
//! unreadable file is always kept beside it (`pyrovision_host_core::store::set_aside`).
//!
//! A start someone made asks: put the last good copy back, start with new settings, or
//! quit. A start no one waits at (`--minimized`, the start at login, or no display to ask
//! on) never asks: it puts the last good copy back, or with none starts fresh, logs it, and
//! the window says so once it opens (`store::unreadable_choice`, `store::recover_unattended`).
//! Two starts at once: only the one holding `store::try_recovery_lock` checks and fixes.
//!
//! Only the window's start comes here: `--diagnostics` and the command-line modes return
//! before this.

use gtk::prelude::*;
use pyrovision_host_core::store::{self, UnreadableChoice};

const RESTORE: u16 = 1;
const FRESH: u16 = 2;

/// Whether the start may go on (`Err` when it may not): `host.json` reads (or is missing),
/// or it was restored or set aside. `Ok(Some(..))` is a sentence for the window (an
/// unattended start fixed the settings by itself).
pub fn settings_usable(minimized: bool) -> Result<Option<String>, ()> {
    let path = store::default_path();
    // No settings folder yet: a first start, nothing to check
    if !path.parent().is_some_and(|d| d.is_dir()) {
        return Ok(None);
    }
    // One start checks and fixes; another one at the same moment stops (the single-instance
    // plugin would end it anyway) rather than wait, maybe on the first one's question. The
    // lock comes before the check: a fix in progress has moved host.json aside for a moment
    let _lock = match store::try_recovery_lock(&path) {
        Ok(Some(lock)) => Some(lock),
        Ok(None) => {
            pyrovision_host_core::hlog!(
                "pyrovision: another start of Pyrovision Host is fixing the settings at {}; \
                 this one stops",
                path.display()
            );
            return Err(());
        }
        Err(e) => {
            pyrovision_host_core::hlog!(
                "pyrovision: couldn't lock the settings at {} for the fix ({e}); going on",
                path.display()
            );
            None
        }
    };
    let Some(u) = store::check_readable(&path) else {
        return Ok(None);
    };
    pyrovision_host_core::hlog!(
        "pyrovision: WARNING: the Host settings at {} don't read (last good copy: {})",
        path.display(),
        match u.backup_devices {
            Some(n) => format!("{n} paired device(s)"),
            None => "none".into(),
        }
    );
    // Started at login: no GTK here at all (no one to ask)
    let unattended = minimized || gtk::init().is_err();
    let done = match store::unreadable_choice(&u, unattended) {
        UnreadableChoice::Restore | UnreadableChoice::Fresh => {
            pyrovision_host_core::hlog!(
                "pyrovision: no one to ask ({}): fixing the settings without asking",
                if minimized {
                    "started minimized"
                } else {
                    "no display"
                }
            );
            return store::recover_unattended(&u).map(Some).map_err(|e| {
                pyrovision_host_core::hlog!(
                    "pyrovision: couldn't fix the Host settings at {}: {e}",
                    path.display()
                );
            });
        }
        UnreadableChoice::Ask => match ask(&u) {
            Some(RESTORE) => store::restore_backup(&path).map(|_| ()),
            Some(FRESH) => store::set_aside(&path).map(|_| ()),
            _ => {
                pyrovision_host_core::hlog!("pyrovision: quit at the unreadable settings");
                return Err(());
            }
        },
    };
    match done {
        Ok(()) => Ok(None),
        Err(e) => {
            pyrovision_host_core::hlog!(
                "pyrovision: couldn't fix the Host settings at {}: {e}",
                path.display()
            );
            Err(())
        }
    }
}

/// The question; the button chosen (`None`: Quit or the dialog closed).
fn ask(u: &store::Unreadable) -> Option<u16> {
    let dialog = gtk::MessageDialog::new(
        None::<&gtk::Window>,
        gtk::DialogFlags::MODAL,
        gtk::MessageType::Warning,
        gtk::ButtonsType::None,
        "Pyrovision Host can't read its settings",
    );
    dialog.set_title("Pyrovision Host");
    let detail = match u.backup_devices {
        Some(n) => format!(
            "The file {} is damaged and is kept as it is. Restore the last good copy ({n} \
             paired device(s)), or start fresh and pair the devices again.",
            u.path.display()
        ),
        None => format!(
            "The file {} is damaged and is kept as it is. There is no copy, so start fresh \
             and pair the devices again.",
            u.path.display()
        ),
    };
    dialog.set_secondary_text(Some(detail.as_str()));
    dialog.add_button("Quit", gtk::ResponseType::Cancel);
    dialog.add_button("Start fresh", gtk::ResponseType::Other(FRESH));
    if u.backup_devices.is_some() {
        dialog.add_button("Restore the copy", gtk::ResponseType::Other(RESTORE));
        dialog.set_default_response(gtk::ResponseType::Other(RESTORE));
    }
    let r = dialog.run();
    dialog.close();
    while gtk::events_pending() {
        gtk::main_iteration();
    }
    match r {
        gtk::ResponseType::Other(n) => Some(n),
        _ => None,
    }
}
