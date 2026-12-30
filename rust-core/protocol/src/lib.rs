//! SensBridge wire protocol.
//!
//! Everything in this crate is pure encoding/decoding: no sockets, clocks or
//! threads. All integers are little-endian. The normative description lives in
//! `docs/PROTOCOL.md`; `tests/protocol/vectors.json` pins the byte layout.

pub mod control;
pub mod fragment;
pub mod header;
pub mod ids;
pub mod model;
pub mod sample;
pub mod sequence;
pub mod sound;
pub mod video;

pub use control::*;
pub use fragment::{fragment_message, Fragment, Reassembler, ReassemblyStats};
pub use header::{flags, Header, Message, MsgType, HEADER_LEN};
pub use ids::*;
pub use model::*;
pub use sample::{ACCURACY_UNKNOWN, Sample, SampleBatch, SampleValues};
pub use sequence::{SequenceTracker, SequenceVerdict};
pub use sound::{SoundBlock, MAX_SOUND_CHANNELS, MAX_SOUND_RATE, MIN_SOUND_RATE};
pub use video::VideoFrame;

/// Lowest protocol version this build can speak.
pub const PROTOCOL_MIN: u8 = 1;
/// Highest protocol version this build can speak.
pub const PROTOCOL_MAX: u8 = 2;

/// Upper bound for one complete (reassembled) message payload.
pub const MAX_MESSAGE_PAYLOAD: usize = 4 * 1024 * 1024;
/// Upper bound for a control payload.
pub const MAX_CONTROL_PAYLOAD: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolError {
    #[error("message truncated: need {need} bytes, have {have}")]
    Truncated { need: usize, have: usize },
    #[error("{extra} trailing bytes after message")]
    TrailingBytes { extra: usize },
    #[error("unsupported protocol version {0}")]
    UnsupportedVersion(u8),
    #[error("unknown message type {0}")]
    UnknownType(u8),
    #[error("payload of {len} bytes exceeds the limit of {max}")]
    TooLarge { len: usize, max: usize },
    #[error("invalid field: {0}")]
    Invalid(&'static str),
    #[error("control payload could not be decoded")]
    Control,
}

/// Choose the highest version both peers support.
pub fn negotiate_version(local: (u8, u8), remote: (u8, u8)) -> Option<u8> {
    if local.0 > local.1 || remote.0 > remote.1 {
        return None;
    }
    let high = local.1.min(remote.1);
    (high >= local.0.max(remote.0)).then_some(high)
}

/// Bounds-checked little-endian reader shared by the binary decoders.
pub(crate) struct Reader<'a> {
    buf: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf }
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8], ProtocolError> {
        if self.buf.len() < n {
            return Err(ProtocolError::Truncated { need: n, have: self.buf.len() });
        }
        let (a, b) = self.buf.split_at(n);
        self.buf = b;
        Ok(a)
    }
    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], ProtocolError> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
    pub fn u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(self.array::<1>()?[0])
    }
    pub fn u16(&mut self) -> Result<u16, ProtocolError> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    pub fn u32(&mut self) -> Result<u32, ProtocolError> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    pub fn u64(&mut self) -> Result<u64, ProtocolError> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.buf)
    }
    pub fn remaining(&self) -> usize {
        self.buf.len()
    }
    pub fn finish(self) -> Result<(), ProtocolError> {
        if self.buf.is_empty() {
            Ok(())
        } else {
            Err(ProtocolError::TrailingBytes { extra: self.buf.len() })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_negotiation() {
        assert_eq!(negotiate_version((1, 3), (2, 5)), Some(3));
        assert_eq!(negotiate_version((1, 1), (1, 1)), Some(1));
        assert_eq!(negotiate_version((1, 1), (2, 3)), None);
        assert_eq!(negotiate_version((3, 1), (1, 3)), None);
    }
}
