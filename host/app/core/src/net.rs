//! LAN-only checks for the Pyrovision link and local subnet discovery.

use std::net::{IpAddr, Ipv4Addr};

/// True for loopback, RFC 1918 and link-local addresses (link API "Transport").
pub fn is_lan(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_lan_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_lan_v4(v4);
            }
            // fe80::/10 link-local
            v6.is_loopback() || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

fn is_lan_v4(ip: Ipv4Addr) -> bool {
    ip.is_loopback() || ip.is_private() || ip.is_link_local()
}

/// An IPv4 network, for example `192.0.2.0/24`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subnet {
    pub addr: Ipv4Addr,
    pub prefix: u8,
}

impl Subnet {
    pub fn new(ip: Ipv4Addr, prefix: u8) -> Subnet {
        let prefix = prefix.min(32);
        let mask = if prefix == 0 {
            0
        } else {
            u32::MAX << (32 - prefix)
        };
        Subnet {
            addr: Ipv4Addr::from(u32::from(ip) & mask),
            prefix,
        }
    }

    pub fn parse(s: &str) -> Option<Subnet> {
        let (a, p) = match s.split_once('/') {
            Some((a, p)) => (a, p.parse().ok()?),
            None => (s, 32),
        };
        Some(Subnet::new(a.parse().ok()?, p))
    }

    pub fn contains(&self, ip: Ipv4Addr) -> bool {
        Subnet::new(ip, self.prefix).addr == self.addr
    }

    /// True if every address of `other` is inside this subnet.
    pub fn covers(&self, other: &Subnet) -> bool {
        self.prefix <= other.prefix && self.contains(other.addr)
    }
}

impl std::fmt::Display for Subnet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.addr, self.prefix)
    }
}

/// Interfaces that are not the LAN (containers, VMs, VPNs).
fn is_virtual_iface(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "docker",
        "br-",
        "veth",
        "virbr",
        "waydroid",
        "tailscale",
        "wg",
        "tun",
        "tap",
        "vmnet",
        "lxc",
        "podman",
        "cni",
        "flannel",
        "zt",
    ];
    PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Private IPv4 subnets of the physical interfaces, from `ip -j -4 addr` output.
pub fn parse_ip_addr_json(json: &str) -> Vec<Subnet> {
    parse_ip_addr_ifaces(json)
        .into_iter()
        .map(|(_, s)| s)
        .collect()
}

/// [`parse_ip_addr_json`] with each subnet's interface name (firewalld binds zones to them).
pub fn parse_ip_addr_ifaces(json: &str) -> Vec<(String, Subnet)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return vec![];
    };
    let mut out = vec![];
    for iface in v.as_array().into_iter().flatten() {
        let name = iface["ifname"].as_str().unwrap_or("");
        if is_virtual_iface(name) || name == "lo" {
            continue;
        }
        for a in iface["addr_info"].as_array().into_iter().flatten() {
            if a["family"].as_str() != Some("inet") {
                continue;
            }
            let (Some(local), Some(prefix)) = (a["local"].as_str(), a["prefixlen"].as_u64()) else {
                continue;
            };
            let Ok(ip) = local.parse::<Ipv4Addr>() else {
                continue;
            };
            if ip.is_private() {
                out.push((name.to_string(), Subnet::new(ip, prefix as u8)));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_addresses() {
        for ok in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.7.238",
            "169.254.3.4",
            "::1",
            "fe80::1",
            "::ffff:192.168.7.5",
        ] {
            assert!(is_lan(ok.parse().unwrap()), "{ok}");
        }
        for bad in [
            "8.8.8.8",
            "172.32.0.1",
            "100.64.0.1",
            "2001:4860::1",
            "::ffff:8.8.8.8",
            "fd00::1",
        ] {
            assert!(!is_lan(bad.parse().unwrap()), "{bad}");
        }
    }

    #[test]
    fn subnets() {
        let s = Subnet::parse("198.51.100.218/24").unwrap();
        assert_eq!(s.to_string(), "198.51.100.0/24");
        assert!(s.contains("198.51.100.5".parse().unwrap()));
        assert!(!s.contains("198.51.101.5".parse().unwrap()));
        assert!(Subnet::parse("198.51.0.0/16").unwrap().covers(&s));
        assert!(!s.covers(&Subnet::parse("198.51.0.0/16").unwrap()));
        assert!(Subnet::parse("0.0.0.0/0").unwrap().covers(&s));
    }

    #[test]
    fn ip_json() {
        let j = r#"[{"ifname":"enp7s0","addr_info":[{"family":"inet","local":"192.168.7.218","prefixlen":24}]},
                   {"ifname":"docker0","addr_info":[{"family":"inet","local":"172.17.0.1","prefixlen":16}]},
                   {"ifname":"wlan0","addr_info":[{"family":"inet","local":"8.8.4.4","prefixlen":24}]}]"#;
        assert_eq!(
            parse_ip_addr_json(j),
            vec![Subnet::parse("192.168.7.0/24").unwrap()]
        );
    }
}
