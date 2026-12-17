//! The PC's graphics chips on Linux, from sysfs: for the diagnostics bundle, the report and
//! Health. Two chips of one vendor (a Ryzen iGPU beside a Radeon card, both amdgpu) are told
//! apart by PCI address, never by vendor.

use serde::Serialize;
use std::path::Path;

/// One graphics chip: a `/sys/class/drm/cardN` with its PCI device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Gpu {
    /// `card1` (its number can change between boots)
    pub card: String,
    /// The PCI address, `0000:0a:00.0` (stable for a slot)
    pub pci: Option<String>,
    /// PCI vendor and device ids, `0x1002` and `0x744c`
    pub vendor: Option<String>,
    pub device: Option<String>,
    pub driver: Option<String>,
    /// The firmware's boot display (`boot_vga`); `None` without the file
    pub boot_vga: Option<bool>,
    /// `/dev/dri/renderD128`
    pub render_node: Option<String>,
    /// The connected outputs, by connector name (`DP-1`)
    pub outputs: Vec<String>,
    /// From the kernel (`product_name`) or the PCI id list (`pci.ids`)
    pub name: Option<String>,
}

/// Where distributions keep the PCI id list (Arch's hwdata, then Debian's).
pub const PCI_IDS: [&str; 2] = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"];

/// Every chip under `drm` (`/sys/class/drm`), by card number. `pci_ids` are tried in order
/// for the names; a missing list leaves the names out.
pub fn scan(drm: &Path, pci_ids: &[&Path]) -> Vec<Gpu> {
    let Ok(rd) = std::fs::read_dir(drm) else {
        return Vec::new();
    };
    let names: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    let mut cards: Vec<(u32, &String)> = names
        .iter()
        .filter_map(|n| Some((n.strip_prefix("card")?.parse().ok()?, n)))
        .collect();
    cards.sort();
    let ids = pci_ids
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let read = |p: &Path| {
        std::fs::read_to_string(p)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    cards
        .into_iter()
        .map(|(_, card)| {
            let dev = drm.join(card).join("device");
            let pci = read(&dev.join("uevent"))
                .and_then(|u| {
                    u.lines()
                        .find_map(|l| l.strip_prefix("PCI_SLOT_NAME="))
                        .map(|v| v.trim().to_ascii_lowercase())
                })
                .or_else(|| {
                    let link = std::fs::read_link(&dev).ok()?;
                    let base = link.file_name()?.to_str()?.to_ascii_lowercase();
                    is_pci_address(&base).then_some(base)
                });
            let vendor = read(&dev.join("vendor"));
            let device = read(&dev.join("device"));
            let driver = std::fs::read_link(dev.join("driver"))
                .ok()
                .and_then(|l| l.file_name().map(|n| n.to_string_lossy().to_string()));
            let boot_vga = read(&dev.join("boot_vga")).map(|v| v == "1");
            let mut render: Vec<String> = std::fs::read_dir(dev.join("drm"))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .filter(|n| n.starts_with("renderD"))
                .collect();
            render.sort();
            // The connectors are `card1-DP-1` beside the card: the dash keeps card10's out
            let prefix = format!("{card}-");
            let mut outputs: Vec<String> = names
                .iter()
                .filter_map(|n| n.strip_prefix(&prefix))
                .filter(|c| {
                    read(&drm.join(format!("{prefix}{c}")).join("status")).as_deref()
                        == Some("connected")
                })
                .map(str::to_string)
                .collect();
            outputs.sort();
            let name = read(&dev.join("product_name"))
                .or_else(|| pci_name(&ids, vendor.as_deref()?, device.as_deref()?));
            Gpu {
                card: card.clone(),
                pci,
                vendor,
                device,
                driver,
                boot_vga,
                render_node: render.first().map(|r| format!("/dev/dri/{r}")),
                outputs,
                name,
            }
        })
        .collect()
}

/// The chips of this PC (`/sys/class/drm`), and the index of the one Hyprland draws the
/// desktop on (see [`hyprland_gpu`]; `None` under another desktop).
#[cfg(target_os = "linux")]
pub fn system() -> (Vec<Gpu>, Option<usize>) {
    use crate::platform::linux::desktop::{current, Desktop};
    let ids: Vec<&Path> = PCI_IDS.iter().map(Path::new).collect();
    let gpus = scan(Path::new("/sys/class/drm"), &ids);
    let desktop = (current() == Desktop::Hyprland)
        .then(|| hyprland_gpu(&gpus, std::env::var("AQ_DRM_DEVICES").ok().as_deref()))
        .flatten();
    (gpus, desktop)
}

#[cfg(not(target_os = "linux"))]
pub fn system() -> (Vec<Gpu>, Option<usize>) {
    (Vec::new(), None)
}

/// The chip Hyprland draws on, by aquamarine's rule (0.15, `scanGPUs`): the first entry of
/// `AQ_DRM_DEVICES` that is a card here (an entry is a path, `/dev/dri/card1` or a link to
/// it: aquamarine drops one it can't canonicalize, a bare `card1` too); else the chip with the most connected built-in
/// panels (eDP, LVDS, DSI); else the boot display. `None` when that leaves a choice (udev
/// order, unknown here). `AQ_DRM_DEVICES` is read from the Host's own environment, which
/// has it when hyprland.conf sets it with `env =`; set elsewhere, the guess can be wrong.
pub fn hyprland_gpu(gpus: &[Gpu], aq_drm_devices: Option<&str>) -> Option<usize> {
    if let Some(list) = aq_drm_devices.filter(|l| !l.trim().is_empty()) {
        return list.split(':').find_map(|entry| {
            let entry = entry.trim();
            let path = std::fs::canonicalize(entry).ok()?;
            let card = path.file_name()?.to_str()?.to_string();
            gpus.iter().position(|g| g.card == card)
        });
    }
    let panels = |g: &Gpu| {
        g.outputs
            .iter()
            .filter(|o| ["eDP-", "LVDS-", "DSI-"].iter().any(|t| o.starts_with(t)))
            .count()
    };
    let mut best: Option<(usize, usize)> = None;
    for (i, g) in gpus.iter().enumerate() {
        let n = panels(g);
        if n > 0 && best.is_none_or(|(_, m)| n > m) {
            best = Some((i, n));
        }
    }
    if let Some((i, _)) = best {
        return Some(i);
    }
    if let Some(i) = gpus.iter().position(|g| g.boot_vga == Some(true)) {
        return Some(i);
    }
    (gpus.len() == 1).then_some(0)
}

/// `0000:0a:00.0`, or the short `0a:00.0`.
pub fn is_pci_address(s: &str) -> bool {
    let hex = |p: &str, n: usize| p.len() == n && p.chars().all(|c| c.is_ascii_hexdigit());
    let Some((rest, func)) = s.rsplit_once('.') else {
        return false;
    };
    let parts: Vec<&str> = rest.split(':').collect();
    let ok = match parts.as_slice() {
        [d, b, s] => hex(d, 4) && hex(b, 2) && hex(s, 2),
        [b, s] => hex(b, 2) && hex(s, 2),
        _ => false,
    };
    ok && func.len() == 1 && func.chars().all(|c| c.is_digit(8))
}

/// A PCI address in its full form, lowercase (`03:00.0` gets the `0000:` domain).
pub fn full_pci_address(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_lowercase();
    if !is_pci_address(&s) {
        return None;
    }
    Some(if s.matches(':').count() == 1 {
        format!("0000:{s}")
    } else {
        s
    })
}

/// "AMD Navi 31 [Radeon RX 7900 XT/7900 XTX/7900 GRE/7900M]" from the PCI id list, for `0x1002` and
/// `0x744c`: the short vendor of [`crate::report::gpu_vendor`] when it has one.
pub fn pci_name(ids: &str, vendor: &str, device: &str) -> Option<String> {
    let v = vendor.trim().trim_start_matches("0x").to_ascii_lowercase();
    let d = device.trim().trim_start_matches("0x").to_ascii_lowercase();
    let mut lines = ids.lines();
    let vendor_name = lines.find_map(|l| {
        let (id, name) = l.split_once("  ")?;
        (!l.starts_with(['\t', '#']) && id.to_ascii_lowercase() == v).then(|| name.trim())
    })?;
    // The vendor's devices follow it, one tab in, until the next vendor line
    let device_name = lines
        .take_while(|l| l.is_empty() || l.starts_with(['\t', '#']))
        .filter(|l| !l.starts_with("\t\t"))
        .find_map(|l| {
            let (id, name) = l.strip_prefix('\t')?.split_once("  ")?;
            (id.to_ascii_lowercase() == d).then(|| name.trim())
        })?;
    let short = crate::report::gpu_vendor(vendor).unwrap_or(vendor_name);
    Some(format!("{short} {device_name}"))
}
