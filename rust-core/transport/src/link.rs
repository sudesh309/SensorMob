use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

/// Largest frame on a byte-stream link: a maximum message plus overhead.
pub const MAX_FRAME: usize = sb_protocol::MAX_MESSAGE_PAYLOAD + 1024;

/// UDP payload budget. 1200 bytes fits every IPv6 path (minimum MTU 1280)
/// without IP fragmentation, including typical VPN overhead.
pub const DATAGRAM_MTU: usize = 1200;

const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum TransportKind {
    Wifi,
    BluetoothClassic,
    BluetoothLe,
}

impl TransportKind {
    /// Whether video may be sent on this link at all.
    ///
    /// RFCOMM delivers at most a few Mbit/s and BLE far less, with head-of-line
    /// blocking that would also delay control and sensor traffic.
    pub fn carries_video(self) -> bool {
        self == Self::Wifi
    }

    /// Whether sound may be sent. Even the lowest rate would fill a BLE link.
    pub fn carries_sound(self) -> bool {
        self != Self::BluetoothLe
    }
}

/// Unblocks and terminates a link from another thread. Must be idempotent.
pub trait Closer: Send + Sync {
    fn close(&self);
}

impl<F: Fn() + Send + Sync> Closer for F {
    fn close(&self) {
        self()
    }
}

/// An ordered, reliable byte stream split for independent reading and writing.
pub struct Link {
    pub kind: TransportKind,
    /// Human-readable peer address, for diagnostics only.
    pub peer: String,
    /// Known for IP links; enables the UDP fast path.
    pub peer_addr: Option<SocketAddr>,
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub closer: Arc<dyn Closer>,
}

/// Something that can (re)open a link to one particular peer.
pub trait LinkProvider: Send + Sync {
    fn kind(&self) -> TransportKind;
    fn connect(&self) -> io::Result<Link>;
}

pub fn link_from_tcp(s: TcpStream) -> io::Result<Link> {
    s.set_nodelay(true)?;
    s.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let peer = s.peer_addr()?;
    let closer = s.try_clone()?;
    Ok(Link {
        kind: TransportKind::Wifi,
        peer: peer.to_string(),
        peer_addr: Some(peer),
        reader: Box::new(io::BufReader::with_capacity(64 * 1024, s.try_clone()?)),
        writer: Box::new(s),
        closer: Arc::new(move || {
            let _ = closer.shutdown(std::net::Shutdown::Both);
        }),
    })
}

pub fn connect_tcp(addr: SocketAddr, timeout: Duration) -> io::Result<Link> {
    link_from_tcp(TcpStream::connect_timeout(&addr, timeout)?)
}

/// Write one length-prefixed frame (`u32` little-endian length).
pub fn write_frame(w: &mut dyn Write, data: &[u8]) -> io::Result<()> {
    if data.is_empty() || data.len() > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "frame size"));
    }
    // One write call, so small frames are not split across packets.
    let mut buf = Vec::with_capacity(4 + data.len());
    buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
    buf.extend_from_slice(data);
    w.write_all(&buf)?;
    w.flush()
}

/// Read one frame of at most `max` bytes.
pub fn read_frame(r: &mut dyn Read, max: usize) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > max.min(MAX_FRAME) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame size"));
    }
    // Grow with the data actually received instead of trusting the length.
    let mut buf = Vec::with_capacity(len.min(64 * 1024));
    if r.take(len as u64).read_to_end(&mut buf)? != len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(buf)
}

/// Run `f`, closing the link if it takes longer than `limit`. Works for every
/// link type, including ones without native timeouts.
pub fn with_deadline<T>(closer: &Arc<dyn Closer>, limit: Duration, f: impl FnOnce() -> T) -> T {
    let (done, wait) = mpsc::channel::<()>();
    let closer = closer.clone();
    let watchdog = std::thread::spawn(move || {
        if wait.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
            closer.close();
        }
    });
    let out = f();
    drop(done);
    let _ = watchdog.join();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Instant;

    #[test]
    fn frames_round_trip_and_limits_hold() {
        let mut buf = Vec::new();
        write_frame(&mut buf, b"abc").unwrap();
        write_frame(&mut buf, &[7; 1000]).unwrap();
        let mut r = buf.as_slice();
        assert_eq!(read_frame(&mut r, 100).unwrap(), b"abc");
        assert!(read_frame(&mut r, 100).is_err());
        assert!(write_frame(&mut buf, b"").is_err());
        assert!(read_frame(&mut [0u8, 0, 0, 0].as_slice(), 10).is_err());
        assert!(read_frame(&mut [5u8, 0, 0, 0, 1].as_slice(), 10).is_err());
    }

    #[test]
    fn deadline_unblocks_a_silent_peer() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let _client = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let mut link = link_from_tcp(l.accept().unwrap().0).unwrap();
        let start = Instant::now();
        let closer = link.closer.clone();
        assert!(with_deadline(&closer, Duration::from_millis(100), || read_frame(&mut link.reader, 10)).is_err());
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
