//! Wake-on-LAN: wake a sleeping host on the local network.
//!
//! Hosts tell viewers their MAC address (in the handshake and over mDNS);
//! viewers remember it, and when the device later doesn't answer they
//! broadcast a "magic packet" (6×0xFF followed by the MAC 16 times) so the
//! network card powers the machine back on.
//!
//! The host must allow it: on Windows enable "Wake on Magic Packet" for the
//! network adapter (and Wake-on-LAN in firmware); on macOS turn on
//! "Wake for network access" (System Settings › Energy / Battery › Options).

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

use anyhow::{bail, Result};

/// MAC address of this machine's primary network interface, as `aa:bb:cc:dd:ee:ff`.
pub fn local_mac() -> Option<String> {
    let mac = mac_address::get_mac_address().ok()??;
    let b = mac.bytes();
    if b.iter().all(|x| *x == 0) {
        return None;
    }
    Some(b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(":"))
}

pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let hex: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 12 {
        return None;
    }
    let mut out = [0u8; 6];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

pub fn magic_packet(mac: [u8; 6]) -> Vec<u8> {
    let mut p = vec![0xFFu8; 6];
    for _ in 0..16 {
        p.extend_from_slice(&mac);
    }
    p
}

/// Broadcasts the magic packet on ports 9 and 7 to the global broadcast
/// address and, if we know the host's last IPv4 address, its /24 subnet.
pub fn wake(mac: &str, last_ip: Option<IpAddr>) -> Result<()> {
    let Some(mac) = parse_mac(mac) else { bail!("invalid MAC address {mac}") };
    let packet = magic_packet(mac);
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    sock.set_broadcast(true)?;
    let mut targets = vec![IpAddr::V4(Ipv4Addr::BROADCAST)];
    if let Some(IpAddr::V4(v4)) = last_ip {
        let o = v4.octets();
        targets.push(IpAddr::V4(Ipv4Addr::new(o[0], o[1], o[2], 255)));
        targets.push(IpAddr::V4(v4)); // some routers forward unicast WOL to a known ARP entry
    }
    let mut sent = 0;
    for ip in targets {
        for port in [9u16, 7] {
            if sock.send_to(&packet, SocketAddr::new(ip, port)).is_ok() {
                sent += 1;
            }
        }
    }
    if sent == 0 {
        bail!("couldn't send the wake-up packet");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_shape() {
        let mac = parse_mac("AA-bb-cc:dd:ee:01").unwrap();
        let p = magic_packet(mac);
        assert_eq!(p.len(), 102);
        assert_eq!(&p[..6], &[0xFF; 6]);
        assert_eq!(&p[6..12], &mac);
        assert_eq!(&p[96..102], &mac);
        assert!(parse_mac("nope").is_none());
    }
}
