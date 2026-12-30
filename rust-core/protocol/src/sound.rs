//! Uncompressed sound. Single samples with their own timestamps would need
//! several times the bandwidth, so a block has one timestamp and a rate.
//!
//! ```text
//! u8  format (=1)   u8 encoding (0 = 16-bit PCM)   u8 channels (1..8)   u8 0
//! u32 rate_hz       u32 take                       u64 first_frame
//! frames * channels * i16
//! ```
//!
//! A frame holds one value per channel. The message header carries the block's
//! number and the acquisition time of its first frame.

use crate::{ProtocolError, Reader};

pub const MIN_SOUND_RATE: u32 = 4_000;
pub const MAX_SOUND_RATE: u32 = 192_000;
pub const MAX_SOUND_CHANNELS: usize = 8;
/// Values in one block, all channels together.
pub const MAX_SOUND_VALUES: usize = 32_768;
const FORMAT: u8 = 1;
const PCM_16: u8 = 0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundBlock {
    pub rate_hz: u32,
    pub channels: u8,
    /// Counts the starts of this microphone; frames are counted per take.
    pub take: u32,
    /// Position of the first frame within the take. Sound that was lost before
    /// it was sent counts too, so gaps are visible and have a length.
    pub first_frame: u64,
    /// Channels interleaved.
    pub pcm: Vec<i16>,
}

impl SoundBlock {
    pub fn frames(&self) -> usize {
        self.pcm.len() / self.channels.max(1) as usize
    }

    pub fn validate(&self) -> Result<(), ProtocolError> {
        let ch = self.channels as usize;
        if ch == 0 || ch > MAX_SOUND_CHANNELS || !(MIN_SOUND_RATE..=MAX_SOUND_RATE).contains(&self.rate_hz) {
            return Err(ProtocolError::Invalid("sound format"));
        }
        if self.pcm.is_empty() || self.pcm.len() > MAX_SOUND_VALUES || !self.pcm.len().is_multiple_of(ch) {
            return Err(ProtocolError::Invalid("sound block length"));
        }
        if self.first_frame.checked_add(MAX_SOUND_VALUES as u64).is_none() {
            return Err(ProtocolError::Invalid("sound position"));
        }
        Ok(())
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(20 + self.pcm.len() * 2);
        v.extend_from_slice(&[FORMAT, PCM_16, self.channels, 0]);
        v.extend_from_slice(&self.rate_hz.to_le_bytes());
        v.extend_from_slice(&self.take.to_le_bytes());
        v.extend_from_slice(&self.first_frame.to_le_bytes());
        self.pcm.iter().for_each(|x| v.extend_from_slice(&x.to_le_bytes()));
        v
    }

    pub fn decode(b: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(b);
        if r.u8()? != FORMAT || r.u8()? != PCM_16 {
            return Err(ProtocolError::Invalid("sound format version"));
        }
        let channels = r.u8()?;
        if r.u8()? != 0 {
            return Err(ProtocolError::Invalid("sound format"));
        }
        let (rate_hz, take, first_frame) = (r.u32()?, r.u32()?, r.u64()?);
        let (pairs, odd) = r.rest().as_chunks::<2>();
        if !odd.is_empty() || pairs.len() > MAX_SOUND_VALUES {
            return Err(ProtocolError::Invalid("sound block length"));
        }
        let b = Self { rate_hz, channels, take, first_frame, pcm: pairs.iter().map(|x| i16::from_le_bytes(*x)).collect() };
        b.validate()?;
        Ok(b)
    }
}
