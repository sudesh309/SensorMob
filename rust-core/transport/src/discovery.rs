//! LAN discovery by broadcast probe and unicast reply (UDP).
//!
//! Replies come back unicast, so Android needs neither a multicast lock nor
//! `CHANGE_WIFI_MULTICAST_STATE`. Results are hints: names, IDs and addresses
//! are unauthenticated until a handshake succeeds.

use crate::RateLimiter;
use sb_protocol::{DeviceId, DeviceKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const DISCOVERY_PORT: u16 = 47800;
const QUERY: &[u8; 5] = b"SBDQ\x01";
const REPLY: &[u8; 5] = b"SBDR\x01";
/// Queries are padded so a reply is never larger than its (spoofable) query;
/// the service is useless as a reflection amplifier.
const QUERY_LEN: usize = 256;
const MAX_NAME: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Announcement {
    pub device_id: DeviceId,
    pub name: String,
    pub kind: DeviceKind,
    pub tcp_port: u16,
    pub pairing_open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovered {
    pub announcement: Announcement,
    pub addr: SocketAddr,
}

/// Answer queries until `stop` is set. `describe` is called per query.
pub fn serve(socket: &UdpSocket, stop: &AtomicBool, describe: impl Fn() -> Announcement) -> io::Result<()> {
    socket.set_read_timeout(Some(Duration::from_millis(250)))?;
    let mut limiter = RateLimiter::new(10, 5.0, 256);
    let mut buf = [0u8; 512];
    while !stop.load(Ordering::Relaxed) {
        let (n, from) = match socket.recv_from(&mut buf) {
            Ok(x) => x,
            Err(e) if is_transient(&e) => continue,
            Err(e) => return Err(e),
        };
        if n != QUERY_LEN || &buf[..5] != QUERY || !limiter.allow(&from.ip(), Instant::now()) {
            continue;
        }
        let mut a = describe();
        while a.name.len() > MAX_NAME {
            a.name.pop();
        }
        let mut out = REPLY.to_vec();
        out.extend_from_slice(&buf[5..13]);
        match postcard::to_allocvec(&a) {
            Ok(b) => out.extend(b),
            Err(_) => continue,
        }
        let _ = socket.send_to(&out, from);
    }
    Ok(())
}

/// Send probes to `targets` for `duration` and collect distinct devices.
pub fn discover(targets: &[SocketAddr], duration: Duration) -> io::Result<Vec<Discovered>> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    s.set_broadcast(true)?;
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).map_err(io::Error::other)?;
    let mut query = QUERY.to_vec();
    query.extend_from_slice(&nonce);
    query.resize(QUERY_LEN, 0);

    let end = Instant::now() + duration;
    let mut next_probe = Instant::now();
    let mut found: BTreeMap<DeviceId, Discovered> = BTreeMap::new();
    let mut last_error = None;
    let mut sent = false;
    let mut buf = [0u8; 512];
    loop {
        let now = Instant::now();
        if now >= end {
            break;
        }
        if now >= next_probe {
            for t in targets {
                match s.send_to(&query, t) {
                    Ok(_) => sent = true,
                    Err(e) => last_error = Some(e),
                }
            }
            next_probe = now + Duration::from_millis(500);
        }
        let wait = end.min(next_probe).saturating_duration_since(now).max(Duration::from_millis(1));
        s.set_read_timeout(Some(wait))?;
        let (n, from) = match s.recv_from(&mut buf) {
            Ok(x) => x,
            Err(e) if is_transient(&e) => continue,
            Err(e) => return Err(e),
        };
        let b = &buf[..n];
        if n < 13 || &b[..5] != REPLY || b[5..13] != nonce {
            continue;
        }
        let Ok(a) = postcard::from_bytes::<Announcement>(&b[13..]) else { continue };
        if a.name.len() > MAX_NAME || a.name.chars().any(char::is_control) || found.len() >= 256 {
            continue;
        }
        let addr = SocketAddr::new(from.ip(), a.tcp_port);
        found.insert(a.device_id, Discovered { announcement: a, addr });
    }
    match last_error {
        Some(e) if !sent => Err(e),
        _ => Ok(found.into_values().collect()),
    }
}

/// Default probe target: the limited broadcast address.
pub fn broadcast_target() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), DISCOVERY_PORT)
}

fn is_transient(e: &io::Error) -> bool {
    use io::ErrorKind::*;
    // ConnectionRefused: ICMP feedback for an earlier send on some systems.
    matches!(e.kind(), WouldBlock | TimedOut | Interrupted | ConnectionRefused | ConnectionReset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn announcement() -> Announcement {
        Announcement {
            device_id: DeviceId([9; 16]),
            name: "n".repeat(200),
            kind: DeviceKind::RaspberryPi,
            tcp_port: 1234,
            pairing_open: true,
        }
    }

    #[test]
    fn finds_nodes_and_ignores_garbage() {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = s.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        let t = std::thread::spawn(move || serve(&s, &st, announcement));
        let probe = UdpSocket::bind("127.0.0.1:0").unwrap();
        probe.send_to(b"SBDQ\x01short", addr).unwrap();
        let found = discover(&[addr], Duration::from_millis(300)).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].addr, "127.0.0.1:1234".parse().unwrap());
        assert_eq!(found[0].announcement.name.len(), MAX_NAME);
        // The unpadded query got no answer.
        probe.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        assert!(probe.recv_from(&mut [0; 64]).is_err());
        stop.store(true, Ordering::Relaxed);
        t.join().unwrap().unwrap();
    }

    #[test]
    fn reply_never_exceeds_query() {
        let mut a = announcement();
        a.name.truncate(MAX_NAME);
        assert!(13 + postcard::to_allocvec(&a).unwrap().len() <= QUERY_LEN);
    }
}
