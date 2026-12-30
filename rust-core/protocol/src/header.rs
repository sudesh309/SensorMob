use crate::{DeviceId, ProtocolError, Reader, SensorId, SessionId, StreamId};
use crate::{MAX_MESSAGE_PAYLOAD, PROTOCOL_MAX, PROTOCOL_MIN};

/// Size of the fixed message header.
pub const HEADER_LEN: usize = 56;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MsgType {
    /// Postcard-encoded [`crate::Control`].
    Control = 1,
    /// [`crate::SampleBatch`].
    SensorBatch = 2,
    /// [`crate::VideoFrame`].
    Video = 3,
    /// [`crate::SoundBlock`]. Since version 2.
    Sound = 4,
}

impl TryFrom<u8> for MsgType {
    type Error = ProtocolError;
    fn try_from(v: u8) -> Result<Self, ProtocolError> {
        Ok(match v {
            1 => Self::Control,
            2 => Self::SensorBatch,
            3 => Self::Video,
            4 => Self::Sound,
            other => return Err(ProtocolError::UnknownType(other)),
        })
    }
}

pub mod flags {
    /// The payload starts with a fragment header.
    pub const FRAGMENT: u16 = 1 << 0;
    /// Video: independently decodable frame.
    pub const KEYFRAME: u16 = 1 << 1;
    /// Video: codec configuration (SPS/PPS), not a displayable frame.
    pub const CODEC_CONFIG: u16 = 1 << 2;
    /// Data comes from a simulated source, never from physical hardware.
    pub const SIMULATED: u16 = 1 << 3;
    pub const KNOWN: u16 = FRAGMENT | KEYFRAME | CODEC_CONFIG | SIMULATED;
}

/// Fixed message header. It is always carried *inside* the AEAD-protected
/// record, so every field is both confidential and authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub version: u8,
    pub msg_type: MsgType,
    pub flags: u16,
    /// Device that originated the data.
    pub device_id: DeviceId,
    pub session_id: SessionId,
    pub stream_id: StreamId,
    pub sensor_id: SensorId,
    /// Per-stream message sequence number.
    pub sequence: u64,
    /// Acquisition timestamp in the source's clock domain (ns).
    pub timestamp_ns: u64,
}

impl Header {
    pub fn encode(&self, payload_len: usize, out: &mut Vec<u8>) {
        out.push(self.version);
        out.push(self.msg_type as u8);
        out.extend_from_slice(&self.flags.to_le_bytes());
        out.extend_from_slice(&(payload_len as u32).to_le_bytes());
        out.extend_from_slice(&self.device_id.0);
        out.extend_from_slice(&self.session_id.0.to_le_bytes());
        out.extend_from_slice(&self.stream_id.0.to_le_bytes());
        out.extend_from_slice(&self.sensor_id.0.to_le_bytes());
        out.extend_from_slice(&self.sequence.to_le_bytes());
        out.extend_from_slice(&self.timestamp_ns.to_le_bytes());
    }
}

/// A complete protocol message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub header: Header,
    pub payload: Vec<u8>,
}

impl Message {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.payload.len() > MAX_MESSAGE_PAYLOAD {
            return Err(ProtocolError::TooLarge { len: self.payload.len(), max: MAX_MESSAGE_PAYLOAD });
        }
        let mut out = Vec::with_capacity(HEADER_LEN + self.payload.len());
        self.header.encode(self.payload.len(), &mut out);
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let version = r.u8()?;
        if !(PROTOCOL_MIN..=PROTOCOL_MAX).contains(&version) {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        let msg_type = MsgType::try_from(r.u8()?)?;
        let flags = r.u16()?;
        if flags & !flags::KNOWN != 0 {
            return Err(ProtocolError::Invalid("unknown header flags"));
        }
        if msg_type == MsgType::Sound && version < 2 {
            return Err(ProtocolError::UnknownType(msg_type as u8));
        }
        let len = r.u32()? as usize;
        if len > MAX_MESSAGE_PAYLOAD {
            return Err(ProtocolError::TooLarge { len, max: MAX_MESSAGE_PAYLOAD });
        }
        let header = Header {
            version,
            msg_type,
            flags,
            device_id: DeviceId(r.array()?),
            session_id: SessionId(r.u64()?),
            stream_id: StreamId(r.u32()?),
            sensor_id: SensorId(r.u32()?),
            sequence: r.u64()?,
            timestamp_ns: r.u64()?,
        };
        let payload = r.take(len)?.to_vec();
        r.finish()?;
        Ok(Self { header, payload })
    }
}
