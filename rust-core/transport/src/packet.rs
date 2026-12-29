//! Turns an ordered packet transport (BLE GATT writes and notifications) into
//! a byte-stream [`Link`].
//!
//! ATT delivers packets in order and acknowledges them on the link layer, but
//! applications can still lose a notification to a full host queue. Each packet
//! therefore carries one rolling sequence byte; a gap ends the link instead of
//! silently corrupting the stream.

use crate::{Closer, Link, TransportKind};
use std::io::{self, Read, Write};
use std::sync::Arc;

pub trait PacketIo: Send + Sync {
    /// Usable packet payload: ATT_MTU - 3 for GATT. Must be at least 2.
    fn max_packet(&self) -> usize;
    /// Blocks until the packet is accepted for in-order delivery.
    fn send(&self, packet: &[u8]) -> io::Result<()>;
    /// Blocks for the next packet; an empty vector means closed.
    fn recv(&self) -> io::Result<Vec<u8>>;
    fn close(&self);
}

pub struct PacketLink;

impl PacketLink {
    pub fn into_link(io: Arc<dyn PacketIo>, kind: TransportKind, peer: String) -> io::Result<Link> {
        if io.max_packet() < 2 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "packet size"));
        }
        let c = io.clone();
        let closer: Arc<dyn Closer> = Arc::new(move || c.close());
        Ok(Link {
            kind,
            peer,
            peer_addr: None,
            reader: Box::new(PacketReader { io: io.clone(), expect: 0, buf: vec![], pos: 0 }),
            writer: Box::new(PacketWriter { io, next: 0 }),
            closer,
        })
    }
}

struct PacketReader {
    io: Arc<dyn PacketIo>,
    expect: u8,
    buf: Vec<u8>,
    pos: usize,
}

impl Read for PacketReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.buf.len() {
            let p = self.io.recv()?;
            if p.is_empty() {
                return Ok(0);
            }
            if p[0] != self.expect {
                self.io.close();
                return Err(io::Error::new(io::ErrorKind::InvalidData, "packet lost or reordered"));
            }
            self.expect = self.expect.wrapping_add(1);
            self.buf = p;
            self.pos = 1;
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

struct PacketWriter {
    io: Arc<dyn PacketIo>,
    next: u8,
}

impl Write for PacketWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        let n = data.len().min(self.io.max_packet() - 1);
        let mut p = Vec::with_capacity(n + 1);
        p.push(self.next);
        p.extend_from_slice(&data[..n]);
        self.io.send(&p)?;
        self.next = self.next.wrapping_add(1);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{read_frame, write_frame};
    use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
    use std::sync::Mutex;

    struct Chan(SyncSender<Vec<u8>>, Mutex<Receiver<Vec<u8>>>, usize);
    impl PacketIo for Chan {
        fn max_packet(&self) -> usize {
            self.2
        }
        fn send(&self, p: &[u8]) -> io::Result<()> {
            assert!(p.len() <= self.2);
            self.0.send(p.to_vec()).map_err(io::Error::other)
        }
        fn recv(&self) -> io::Result<Vec<u8>> {
            Ok(self.1.lock().unwrap().recv().unwrap_or_default())
        }
        fn close(&self) {}
    }

    #[test]
    fn frames_survive_every_mtu() {
        for mtu in [2, 20, 23, 182, 244, 512] {
            let (tx, rx) = sync_channel(10_000);
            let mut l = PacketLink::into_link(Arc::new(Chan(tx, Mutex::new(rx), mtu)), TransportKind::BluetoothLe, "x".into()).unwrap();
            let data: Vec<u8> = (0..3000).map(|i| i as u8).collect();
            write_frame(&mut l.writer, &data).unwrap();
            assert_eq!(read_frame(&mut l.reader, 5000).unwrap(), data);
        }
    }

    #[test]
    fn a_lost_packet_is_an_error_not_corruption() {
        let (tx, rx) = sync_channel(10);
        for seq in [0u8, 2] {
            tx.send(vec![seq, 1, 0, 0, 0]).unwrap();
        }
        let mut l = PacketLink::into_link(Arc::new(Chan(tx, Mutex::new(rx), 20)), TransportKind::BluetoothLe, "x".into()).unwrap();
        assert_eq!(read_frame(&mut l.reader, 10).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
