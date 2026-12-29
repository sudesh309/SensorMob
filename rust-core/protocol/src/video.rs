use crate::{ProtocolError, Reader};

/// One encoded access unit. Payload layout: `format: u8 (=1), codec: u8,
/// rotation: u16 (degrees), frame_index: u64, data`.
/// Keyframe / codec-config markers travel in the message header flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFrame {
    pub codec: crate::VideoCodec,
    pub rotation_deg: u16,
    pub frame_index: u64,
    pub data: Vec<u8>,
}

const FORMAT: u8 = 1;

impl VideoFrame {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(12 + self.data.len());
        v.push(FORMAT);
        v.push(self.codec as u8);
        v.extend_from_slice(&self.rotation_deg.to_le_bytes());
        v.extend_from_slice(&self.frame_index.to_le_bytes());
        v.extend_from_slice(&self.data);
        v
    }

    pub fn decode(b: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(b);
        if r.u8()? != FORMAT {
            return Err(ProtocolError::Invalid("video format version"));
        }
        let codec = match r.u8()? {
            0 => crate::VideoCodec::H264,
            1 => crate::VideoCodec::Mjpeg,
            _ => return Err(ProtocolError::Invalid("video codec")),
        };
        let rotation_deg = r.u16()?;
        if ![0, 90, 180, 270].contains(&rotation_deg) {
            return Err(ProtocolError::Invalid("rotation"));
        }
        Ok(Self { codec, rotation_deg, frame_index: r.u64()?, data: r.rest().to_vec() })
    }
}
