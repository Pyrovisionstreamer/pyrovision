//! GNOME and KDE, phase 1 (GNOME/KDE plan §4.5, §4.7 items 1, 3 and 8): the engine streams a
//! desk monitor as it is (`output_name`, the portal's or KWin's choice), and the Host changes
//! nothing on the desktop. No Pyrovision screen (`display prepare` is refused at once, so the
//! engine streams the monitor without waiting), no window list or moves, no thumbnails (grim
//! needs wlroots' screencopy), no pointer shortcut or touch pinning (the trait defaults), and
//! no Hyprland or Omarchy command. The monitor lists and power are each desktop's own:
//! [`super::gnome`] (P1.9) and [`super::kde`] (P1.8).

use super::*;

const NO_SCREEN: &str =
    "On this desktop a device gets no display of its own: the engine streams a PC monitor";
const NO_WINDOWS: &str = "Pyrovision Host can't move programs on this desktop";
const NO_THUMBNAILS: &str = "No thumbnails on this desktop";

/// Outputs, windows and thumbnails on a desktop where the Host only lets the engine stream a
/// desk monitor.
#[derive(Default)]
pub struct DeskOnly;

impl Outputs for DeskOnly {
    fn list(&self) -> Result<Vec<Monitor>> {
        Ok(Vec::new())
    }
    fn create_virtual(&self, _mode: Mode) -> Result<()> {
        Err(Error::conflict(NO_SCREEN))
    }
    fn set_virtual_mode(&self, _mode: Mode) -> Result<()> {
        Err(Error::conflict(NO_SCREEN))
    }
    fn remove_virtual(&self) -> Result<()> {
        // Nothing was made, so nothing is left to remove
        Ok(())
    }
    fn makes_screen(&self) -> bool {
        false
    }
}

impl super::Windows for DeskOnly {
    fn list(&self) -> Result<Vec<Window>> {
        Ok(Vec::new())
    }
    fn move_to_output(&self, _window_id: &str, _connector: &str) -> Result<()> {
        Err(Error::conflict(NO_WINDOWS))
    }
    fn set_fullscreen(&self, _window_id: &str, _on: bool) -> Result<()> {
        Err(Error::conflict(NO_WINDOWS))
    }
    fn restore(&self, _window_id: &str, _placement: &Placement) -> Result<()> {
        Err(Error::conflict(NO_WINDOWS))
    }
    fn close(&self, _window_id: &str) -> Result<()> {
        Err(Error::conflict(NO_WINDOWS))
    }
    fn program_on_output(&self, _connector: &str) -> Result<bool> {
        Ok(false)
    }
    fn manages_windows(&self) -> bool {
        false
    }
}

impl Thumbnails for DeskOnly {
    fn output(&self, _monitor: &Monitor, _max_width: u32) -> Result<Vec<u8>> {
        Err(Error::not_found(NO_THUMBNAILS))
    }
    fn window(&self, _window: &Window, _max_width: u32) -> Result<Vec<u8>> {
        Err(Error::not_found(NO_THUMBNAILS))
    }
}
