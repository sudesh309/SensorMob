//! Append-only chunk container (`.sbr`) for sensor samples, sound and frame indexes.
//!
//! ```text
//! file   := "SBREC\0\0\x01" u32 meta_len  meta_json  u32 crc32(meta_json)  chunk*
//! chunk  := "SBCH" u8 kind u8[3]=0 u32 payload_len u32 count
//!           u64 first_sequence u64 first_timestamp_ns payload
//!           u32 crc32(everything in the chunk before this field)
//! kind 1 := payload is a `SampleBatch` exactly as sent on the wire
//! kind 2 := payload is count * { u64 seq, u64 timestamp_ns, u32 size, u8 flags, u8 segment }
//! kind 3 := payload is one `SoundBlock` exactly as sent on the wire; count = 1
//! ```
//!
//! Files with sound are version 2 (last byte of the magic number is 2); all
//! others stay version 1.
//!
//! Each chunk is self-checking, so after a crash everything up to the last
//! complete chunk is recoverable by truncation.

use crate::RecorderError;
use sb_protocol::{SampleBatch, SoundBlock};
use std::io::{Read, Write};

const FILE_MAGIC: &[u8; 7] = b"SBREC\0\0";
const CHUNK_MAGIC: &[u8; 4] = b"SBCH";
const CHUNK_HEADER: usize = 32;
const MAX_META: usize = 1 << 20;
const MAX_CHUNK: usize = 16 << 20;
pub const VERSION: u8 = 1;
/// Version of files that contain sound.
pub const SOUND_VERSION: u8 = 2;
pub const FRAME_ENTRY_LEN: usize = 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ChunkKind {
    Samples = 1,
    Frames = 2,
    Sound = 3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub kind: ChunkKind,
    pub count: u32,
    pub first_sequence: u64,
    pub first_timestamp_ns: u64,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameEntry {
    pub sequence: u64,
    pub timestamp_ns: u64,
    pub size: u32,
    pub keyframe: bool,
    /// Number of the MP4 segment that contains the frame.
    pub segment: u8,
}

pub fn write_file_header(w: &mut dyn Write, version: u8, meta: &[u8]) -> std::io::Result<()> {
    w.write_all(FILE_MAGIC)?;
    w.write_all(&[version])?;
    w.write_all(&(meta.len() as u32).to_le_bytes())?;
    w.write_all(meta)?;
    w.write_all(&crc32fast::hash(meta).to_le_bytes())
}

impl Chunk {
    pub fn samples(b: &SampleBatch) -> Self {
        Self {
            kind: ChunkKind::Samples,
            count: b.len() as u32,
            first_sequence: b.first().sequence,
            first_timestamp_ns: b.first().timestamp_ns,
            payload: b.encode(),
        }
    }

    /// `frames` must not be empty.
    pub fn frames(frames: &[FrameEntry]) -> Self {
        let mut payload = Vec::with_capacity(frames.len() * FRAME_ENTRY_LEN);
        for f in frames {
            payload.extend_from_slice(&f.sequence.to_le_bytes());
            payload.extend_from_slice(&f.timestamp_ns.to_le_bytes());
            payload.extend_from_slice(&f.size.to_le_bytes());
            payload.push(f.keyframe as u8);
            payload.push(f.segment);
        }
        Self {
            kind: ChunkKind::Frames,
            count: frames.len() as u32,
            first_sequence: frames[0].sequence,
            first_timestamp_ns: frames[0].timestamp_ns,
            payload,
        }
    }

    /// `block` is an encoded [`SoundBlock`].
    pub fn sound(sequence: u64, timestamp_ns: u64, block: Vec<u8>) -> Self {
        Self { kind: ChunkKind::Sound, count: 1, first_sequence: sequence, first_timestamp_ns: timestamp_ns, payload: block }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(CHUNK_HEADER + self.payload.len() + 4);
        v.extend_from_slice(CHUNK_MAGIC);
        v.extend_from_slice(&[self.kind as u8, 0, 0, 0]);
        v.extend_from_slice(&(self.payload.len() as u32).to_le_bytes());
        v.extend_from_slice(&self.count.to_le_bytes());
        v.extend_from_slice(&self.first_sequence.to_le_bytes());
        v.extend_from_slice(&self.first_timestamp_ns.to_le_bytes());
        v.extend_from_slice(&self.payload);
        let crc = crc32fast::hash(&v);
        v.extend_from_slice(&crc.to_le_bytes());
        v
    }

    pub fn decode_samples(&self) -> Result<SampleBatch, RecorderError> {
        if self.kind != ChunkKind::Samples {
            return Err(RecorderError::Corrupt("not a sample chunk"));
        }
        SampleBatch::decode(&self.payload).map_err(|_| RecorderError::Corrupt("sample batch"))
    }

    pub fn decode_sound(&self) -> Result<SoundBlock, RecorderError> {
        if self.kind != ChunkKind::Sound || self.count != 1 {
            return Err(RecorderError::Corrupt("not a sound chunk"));
        }
        SoundBlock::decode(&self.payload).map_err(|_| RecorderError::Corrupt("sound block"))
    }

    pub fn decode_frames(&self) -> Result<Vec<FrameEntry>, RecorderError> {
        if self.kind != ChunkKind::Frames || self.payload.len() != self.count as usize * FRAME_ENTRY_LEN {
            return Err(RecorderError::Corrupt("frame index chunk"));
        }
        let u64_at = |b: &[u8], i: usize| u64::from_le_bytes(b[i..i + 8].try_into().expect("8 bytes"));
        Ok(self
            .payload
            .as_chunks::<FRAME_ENTRY_LEN>()
            .0
            .iter()
            .map(|b| FrameEntry {
                sequence: u64_at(b, 0),
                timestamp_ns: u64_at(b, 8),
                size: u32::from_le_bytes(b[16..20].try_into().expect("4 bytes")),
                keyframe: b[20] != 0,
                segment: b[21],
            })
            .collect())
    }
}

/// Streaming reader. `valid_len` is the offset up to which the file is intact.
pub struct ContainerReader<R> {
    r: R,
    pub meta: serde_json::Value,
    valid_len: u64,
}

impl<R: Read> ContainerReader<R> {
    pub fn open(mut r: R) -> Result<Self, RecorderError> {
        let mut head = [0u8; 12];
        r.read_exact(&mut head).map_err(|_| RecorderError::Corrupt("file header"))?;
        let len = u32::from_le_bytes(head[8..].try_into().expect("4 bytes")) as usize;
        if &head[..7] != FILE_MAGIC || !(VERSION..=SOUND_VERSION).contains(&head[7]) || len > MAX_META {
            return Err(RecorderError::Corrupt("file header"));
        }
        let mut meta = vec![0; len + 4];
        r.read_exact(&mut meta).map_err(|_| RecorderError::Corrupt("file metadata"))?;
        let crc = meta.split_off(len);
        if crc32fast::hash(&meta).to_le_bytes() != crc[..] {
            return Err(RecorderError::Corrupt("file metadata checksum"));
        }
        Ok(Self { r, meta: serde_json::from_slice(&meta)?, valid_len: (12 + len + 4) as u64 })
    }

    pub fn valid_len(&self) -> u64 {
        self.valid_len
    }

    /// `Ok(None)` only at a clean end of file.
    pub fn next_chunk(&mut self) -> Result<Option<Chunk>, RecorderError> {
        let mut h = [0u8; CHUNK_HEADER];
        let mut got = 0;
        while got < CHUNK_HEADER {
            match self.r.read(&mut h[got..])? {
                0 if got == 0 => return Ok(None),
                0 => return Err(RecorderError::Corrupt("truncated chunk")),
                n => got += n,
            }
        }
        let u32_at = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().expect("4 bytes"));
        let u64_at = |i: usize| u64::from_le_bytes(h[i..i + 8].try_into().expect("8 bytes"));
        let len = u32_at(8) as usize;
        if &h[..4] != CHUNK_MAGIC || len > MAX_CHUNK {
            return Err(RecorderError::Corrupt("chunk header"));
        }
        let kind = match h[4] {
            1 => ChunkKind::Samples,
            2 => ChunkKind::Frames,
            3 => ChunkKind::Sound,
            _ => return Err(RecorderError::Corrupt("chunk kind")),
        };
        let mut payload = Vec::new();
        self.r.by_ref().take(len as u64 + 4).read_to_end(&mut payload)?;
        if payload.len() != len + 4 {
            return Err(RecorderError::Corrupt("truncated chunk"));
        }
        let crc = payload.split_off(len);
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&h);
        hasher.update(&payload);
        if hasher.finalize().to_le_bytes() != crc[..] {
            return Err(RecorderError::Corrupt("chunk checksum"));
        }
        self.valid_len += (CHUNK_HEADER + len + 4) as u64;
        Ok(Some(Chunk {
            kind,
            count: u32_at(12),
            first_sequence: u64_at(16),
            first_timestamp_ns: u64_at(24),
            payload,
        }))
    }
}
