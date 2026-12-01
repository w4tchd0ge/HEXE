//! Is an address this machine, and does it reach one of HEXE's own
//! listeners? Shared by the managed browser's listener (Q10, QA-1770) and
//! the Apprentice driver's endpoint check (AP6, QA-1681/1747).
//!
//! A listener bound to a wildcard (`0.0.0.0`, `::`) answers on **every**
//! address of the machine — loopback and the LAN addresses of its
//! interfaces alike — so a destination `192.168.1.20:8080` is HEXE's own
//! proxy when that is this machine's address and the proxy listens on
//! `0.0.0.0:8080`. Whether an address is this machine's is asked of the
//! kernel without a crate or an interface walk: binding a UDP socket to
//! `(ip, 0)` succeeds only for an address assigned to a local interface
//! (`EADDRNOTAVAIL` otherwise). No packet is sent.

use std::net::{IpAddr, SocketAddr, UdpSocket};

/// True if `ip` is this machine: loopback, unspecified (dialling `0.0.0.0`
/// reaches the local host) or an address of one of its interfaces.
pub fn is_local_address(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    if ip.is_loopback() || ip.is_unspecified() {
        return true;
    }
    // A link-local IPv6 address needs a scope id to bind; such a
    // destination is refused by its own rule wherever this is used.
    if let IpAddr::V6(v6) = ip {
        if (v6.segments()[0] & 0xffc0) == 0xfe80 {
            return false;
        }
    }
    UdpSocket::bind(SocketAddr::new(ip, 0)).is_ok()
}

/// True when dialling `addr` reaches the listener bound at `own`: the same
/// port, and the same IP; or `own` is a wildcard bind and `addr` is this
/// machine ([`is_local_address`]); or `addr` is unspecified and `own` is
/// loopback (connecting to `0.0.0.0` reaches the local host).
pub fn reaches_listener(own: SocketAddr, addr: SocketAddr) -> bool {
    if own.port() != addr.port() || own.port() == 0 {
        return false;
    }
    let (own_ip, ip) = (own.ip().to_canonical(), addr.ip().to_canonical());
    if own_ip == ip {
        return true;
    }
    if own_ip.is_unspecified() {
        return is_local_address(ip);
    }
    ip.is_unspecified() && (own_ip.is_loopback() || is_local_address(own_ip))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    fn sa(s: &str) -> SocketAddr {
        s.parse()
            .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 0)))
    }

    #[test]
    fn loopback_and_unspecified_are_local() {
        assert!(is_local_address(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(is_local_address(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(is_local_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED)));
        assert!(is_local_address(
            "::ffff:127.0.0.1"
                .parse()
                .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
        ));
        // TEST-NET-3 is never assigned to a test machine.
        assert!(!is_local_address(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7))));
        assert!(!is_local_address(
            "fe80::1".parse().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
        ));
    }

    #[test]
    fn a_wildcard_listener_is_reached_through_every_local_address() {
        let any = sa("0.0.0.0:8080");
        assert!(reaches_listener(any, sa("127.0.0.1:8080")));
        assert!(reaches_listener(any, sa("0.0.0.0:8080")));
        assert!(!reaches_listener(any, sa("127.0.0.1:8081")));
        assert!(!reaches_listener(any, sa("203.0.113.7:8080")));
        assert!(reaches_listener(sa("127.0.0.1:8080"), sa("0.0.0.0:8080")));
        assert!(reaches_listener(sa("127.0.0.1:8080"), sa("127.0.0.1:8080")));
        assert!(!reaches_listener(
            sa("127.0.0.1:8080"),
            sa("203.0.113.7:8080")
        ));
        // Port 0 is an unbound placeholder, never matched.
        assert!(!reaches_listener(sa("127.0.0.1:0"), sa("127.0.0.1:0")));
    }

    /// QA-1681: the machine's own non-loopback address (found by asking the
    /// kernel which source address a route would use; no packet is sent)
    /// reaches a wildcard-bound listener.
    #[test]
    fn the_hosts_own_lan_address_reaches_a_wildcard_listener() {
        let Ok(probe) = UdpSocket::bind("0.0.0.0:0") else {
            return;
        };
        // `connect` on UDP only picks a route; nothing is sent.
        if probe.connect("192.0.2.1:9").is_err() {
            return; // no route at all: nothing to compare
        }
        let Ok(local) = probe.local_addr() else {
            return;
        };
        let ip = local.ip();
        if ip.is_loopback() || ip.is_unspecified() {
            return;
        }
        assert!(is_local_address(ip), "{ip} is this machine's");
        assert!(reaches_listener(
            sa("0.0.0.0:8080"),
            SocketAddr::new(ip, 8080)
        ));
        assert!(!reaches_listener(
            sa("127.0.0.1:8080"),
            SocketAddr::new(ip, 8080)
        ));
    }
}
