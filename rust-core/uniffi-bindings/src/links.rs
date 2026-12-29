//! Lets Kotlin supply Bluetooth connections. Everything read and written here
//! is already encrypted; the platform side only moves bytes.

use crate::types::Transport;
use sb_transport::{Closer, Link, LinkProvider, PacketIo, PacketLink, TransportKind};
use std::io::{self, Read, Write};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, thiserror::Error, uniffi::Error)]
pub enum LinkError {
    #[error("{reason}")]
    Failed { reason: String },
}

/// Unexpected Kotlin exceptions become ordinary link errors.
impl From<uniffi::UnexpectedUniFFICallbackError> for LinkError {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed { reason: e.reason.lines().next().unwrap_or_default().into() } // the rest is a stack trace
    }
}

fn io_err(e: LinkError) -> io::Error {
    io::Error::other(e.to_string())
}

/// An open byte stream, such as an RFCOMM socket. `read` and `write` are called
/// from different threads at the same time; `disconnect` must unblock both.
#[uniffi::export(with_foreign)]
pub trait ByteLink: Send + Sync {
    /// Block for up to `max` bytes; an empty result means closed.
    fn read(&self, max: u32) -> Result<Vec<u8>, LinkError>;
    /// Block until everything is written.
    fn write(&self, data: Vec<u8>) -> Result<(), LinkError>;
    fn disconnect(&self);
    fn peer(&self) -> String;
}

/// An open packet channel, such as a GATT connection. Same threading rules.
#[uniffi::export(with_foreign)]
pub trait PacketLinkIo: Send + Sync {
    /// Usable bytes per packet: ATT MTU minus 3.
    fn max_packet(&self) -> u32;
    fn send(&self, packet: Vec<u8>) -> Result<(), LinkError>;
    /// Block for the next packet; an empty result means closed.
    fn receive(&self) -> Result<Vec<u8>, LinkError>;
    fn disconnect(&self);
    fn peer(&self) -> String;
}

/// Opens connections to one device whenever the core needs one. Exactly one of
/// the two functions must return a link, according to `transport`.
#[uniffi::export(with_foreign)]
pub trait LinkOpener: Send + Sync {
    fn transport(&self) -> Transport;
    fn open_bytes(&self) -> Result<Option<Arc<dyn ByteLink>>, LinkError>;
    fn open_packets(&self) -> Result<Option<Arc<dyn PacketLinkIo>>, LinkError>;
}

pub(crate) struct Opener(pub Arc<dyn LinkOpener>);

impl LinkProvider for Opener {
    fn kind(&self) -> TransportKind {
        self.0.transport().into()
    }
    fn connect(&self) -> io::Result<Link> {
        let kind = self.kind();
        if let Some(l) = self.0.open_bytes().map_err(io_err)? {
            let c = l.clone();
            let closer: Arc<dyn Closer> = Arc::new(move || c.disconnect());
            return Ok(Link {
                kind,
                peer: l.peer(),
                peer_addr: None,
                reader: Box::new(Reader { link: l.clone(), buf: vec![], pos: 0 }),
                writer: Box::new(Writer(l)),
                closer,
            });
        }
        let p = self.0.open_packets().map_err(io_err)?.ok_or_else(|| io::Error::other("no link was opened"))?;
        let peer = p.peer();
        PacketLink::into_link(Arc::new(Packets(p)), kind, peer)
    }
}

struct Reader {
    link: Arc<dyn ByteLink>,
    buf: Vec<u8>,
    pos: usize,
}
impl Read for Reader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos == self.buf.len() {
            self.buf = self.link.read(4096).map_err(io_err)?;
            self.pos = 0;
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

struct Writer(Arc<dyn ByteLink>);
impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data.to_vec()).map_err(io_err)?;
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Packets(Arc<dyn PacketLinkIo>);
impl PacketIo for Packets {
    fn max_packet(&self) -> usize {
        self.0.max_packet() as usize
    }
    fn send(&self, p: &[u8]) -> io::Result<()> {
        self.0.send(p.to_vec()).map_err(io_err)
    }
    fn recv(&self) -> io::Result<Vec<u8>> {
        self.0.receive().map_err(io_err)
    }
    fn close(&self) {
        self.0.disconnect()
    }
}
