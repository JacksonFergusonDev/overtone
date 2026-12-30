//! Local network address discovery (LAN and Tailscale) for companion pairing.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};

/// Tailscale's own resolver address, routed only while Tailscale is connected.
const TAILSCALE_SERVICE_IP: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 100);

/// Detects the IPv4 addresses a phone can reach this computer at: the LAN
/// address first, then the Tailscale address when Tailscale is connected.
#[must_use]
pub fn reachable_urls(port: u16) -> Vec<String> {
    let lan = local_ipv4_toward(Ipv4Addr::new(1, 1, 1, 1));
    let tailscale = local_ipv4_toward(TAILSCALE_SERVICE_IP).filter(|ip| is_tailscale_address(*ip));
    let mut addresses: Vec<Ipv4Addr> = Vec::new();
    for ip in [lan, tailscale].into_iter().flatten() {
        if !addresses.contains(&ip) {
            addresses.push(ip);
        }
    }
    if addresses.is_empty() {
        addresses.push(Ipv4Addr::LOCALHOST);
    }
    addresses
        .into_iter()
        .map(|ip| format!("http://{ip}:{port}"))
        .collect()
}

/// Whether `ip` is in `100.64.0.0/10`, the range Tailscale assigns from.
const fn is_tailscale_address(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && b & 0b1100_0000 == 64
}

/// The local address the OS would use to reach `target`. Connecting a UDP
/// socket only consults the routing table; no packet is sent.
fn local_ipv4_toward(target: Ipv4Addr) -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    sock.connect((target, 80)).ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_tailscale_addresses() {
        assert!(is_tailscale_address(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(is_tailscale_address(Ipv4Addr::new(100, 127, 255, 254)));
        assert!(!is_tailscale_address(Ipv4Addr::new(100, 128, 0, 1)));
        assert!(!is_tailscale_address(Ipv4Addr::new(192, 168, 1, 10)));
    }
}
