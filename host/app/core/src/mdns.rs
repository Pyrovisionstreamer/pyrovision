//! mDNS advertisement of the Pyrovision link: `_pyrovision._tcp.local.`

use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};

pub const SERVICE_TYPE: &str = "_pyrovision._tcp.local.";

/// Keeps the advertisement alive; dropping it withdraws the service.
pub struct Advertisement {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Advertisement {
    pub fn start(host_id: &str, host_name: &str, port: u16) -> Result<Self, String> {
        let daemon = ServiceDaemon::new().map_err(|e| e.to_string())?;
        // IPv4 only: the link listens on 0.0.0.0, so an
        // advertised IPv6 address only made clients try it first and fail (an Android phone,
        // 2026-10-22: "no link at [fd00:...]:47970" before the IPv4 address worked).
        daemon
            .disable_interface(IfKind::IPv6)
            .map_err(|e| e.to_string())?;
        // Instance names are limited to 63 bytes; keep it readable.
        let instance: String = host_name.chars().take(40).collect();
        let instance = if instance.trim().is_empty() {
            "Pyrovision".to_string()
        } else {
            instance
        };
        let hostname = format!(
            "{}.local.",
            host_name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect::<String>()
                .trim_matches('-')
                .to_lowercase()
        );
        let props = [("id", host_id), ("name", host_name), ("v", "1")];
        let info = ServiceInfo::new(SERVICE_TYPE, &instance, &hostname, "", port, &props[..])
            .map_err(|e| e.to_string())?
            .enable_addr_auto();
        let fullname = info.get_fullname().to_string();
        daemon.register(info).map_err(|e| e.to_string())?;
        Ok(Advertisement { daemon, fullname })
    }
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        // The goodbye goes out before the daemon stops (briefly: a quit or a re-advertise
        // waits for it)
        if let Ok(done) = self.daemon.unregister(&self.fullname) {
            let _ = done.recv_timeout(std::time::Duration::from_millis(500));
        }
        let _ = self.daemon.shutdown();
    }
}
