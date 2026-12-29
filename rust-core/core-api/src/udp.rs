//! Node-wide UDP receive loop. One socket serves every session; the clear
//! session index in each record selects the keys, nothing more.

use crate::{lock, node::Inner};
use sb_crypto::SessionCrypto;
use sb_protocol::Message;
use std::net::UdpSocket;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::Duration;

pub(crate) fn run(inner: Arc<Inner>, socket: Arc<UdpSocket>) {
    let _ = socket.set_read_timeout(Some(Duration::from_millis(250)));
    let mut buf = vec![0u8; 2048];
    while !inner.stopping() {
        let (n, from) = match socket.recv_from(&mut buf) {
            Ok(x) => x,
            Err(e) => {
                use std::io::ErrorKind::*;
                if !matches!(e.kind(), WouldBlock | TimedOut | Interrupted | ConnectionRefused | ConnectionReset) {
                    log::warn!("udp receive: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
                continue;
            }
        };
        let rec = &buf[..n];
        let Some(s) = SessionCrypto::peek_index(rec).and_then(|i| inner.session_by_index(i)) else {
            continue;
        };
        let Ok(plain) = lock(&s.dgram_rx).open(rec) else {
            s.counters.rx_rejected.fetch_add(1, Relaxed);
            continue;
        };
        s.on_datagram_from(from);
        s.counters.rx_datagrams.fetch_add(1, Relaxed);
        s.counters.rx_bytes.fetch_add(n as u64, Relaxed);
        let whole = Message::decode(&plain).and_then(|m| lock(&s.reassembler).push(m, crate::now_ns()));
        match whole {
            Ok(None) => {}
            Ok(Some(m)) => {
                if let Err(e) = inner.on_message(&s, m, true) {
                    s.close(&e);
                }
            }
            Err(_) => {
                s.counters.rx_rejected.fetch_add(1, Relaxed);
            }
        }
    }
}
