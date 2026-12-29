//! Minimal fragmented-MP4 writer for one H.264 or MJPEG video track.
//!
//! Fragmented, because the file is then playable up to the last complete
//! fragment after a crash; classic MP4 is unreadable until its index is
//! written at the very end. Assumes no B-frames (decode order = display order),
//! which every SensBridge encoder is configured for.

use sb_protocol::{VideoCodec, VideoParams};
use std::io::{self, Write};

const TIMESCALE: u32 = 1_000_000;

struct Pending {
    timestamp_ns: u64,
    keyframe: bool,
    data: Vec<u8>,
}

pub struct Fmp4Writer<W: Write> {
    out: W,
    codec: VideoCodec,
    base_ns: Option<u64>,
    fragment: u32,
    pending: Vec<Pending>,
    last_duration: u32,
    default_duration: u32,
}

/// Split an Annex-B byte stream into NAL units without start codes.
pub fn split_annex_b(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i..i + 3] == [0, 0, 1] {
            starts.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    starts
        .iter()
        .enumerate()
        .filter_map(|(n, s)| {
            let end = starts.get(n + 1).copied().unwrap_or(data.len());
            let mut nal = &data[s + 3..end];
            // Zero bytes before the next start code belong to that start code.
            while let [rest @ .., 0] = nal {
                nal = rest;
            }
            (!nal.is_empty()).then_some(nal)
        })
        .collect()
}

fn bx(kind: &[u8; 4], body: &[&[u8]]) -> Vec<u8> {
    let len = 8 + body.iter().map(|b| b.len()).sum::<usize>();
    let mut v = Vec::with_capacity(len);
    v.extend_from_slice(&(len as u32).to_be_bytes());
    v.extend_from_slice(kind);
    body.iter().for_each(|b| v.extend_from_slice(b));
    v
}

fn full(kind: &[u8; 4], version: u8, flags: u32, body: &[&[u8]]) -> Vec<u8> {
    let vf = ((version as u32) << 24 | flags).to_be_bytes();
    let mut parts: Vec<&[u8]> = vec![&vf];
    parts.extend_from_slice(body);
    bx(kind, &parts)
}

fn matrix(rotation: u16) -> [u8; 36] {
    const ONE: i32 = 0x10000;
    let (a, b, c, d) = match rotation {
        90 => (0, ONE, -ONE, 0),
        180 => (-ONE, 0, 0, -ONE),
        270 => (0, -ONE, ONE, 0),
        _ => (ONE, 0, 0, ONE),
    };
    let mut m = [0u8; 36];
    for (i, v) in [a, b, 0, c, d, 0, 0, 0, 0x4000_0000].into_iter().enumerate() {
        m[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    m
}

fn avcc(config: &[u8]) -> io::Result<Vec<u8>> {
    let nals = split_annex_b(config);
    let pick = |t: u8| nals.iter().copied().filter(move |n| n[0] & 0x1f == t).collect::<Vec<_>>();
    let (sps, pps) = (pick(7), pick(8));
    if sps.is_empty() || pps.is_empty() || sps[0].len() < 4 || sps.len() > 31 || pps.len() > 255 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "H.264 configuration lacks SPS or PPS"));
    }
    let mut v = vec![1, sps[0][1], sps[0][2], sps[0][3], 0xff, 0xe0 | sps.len() as u8];
    for s in &sps {
        v.extend_from_slice(&(s.len() as u16).to_be_bytes());
        v.extend_from_slice(s);
    }
    v.push(pps.len() as u8);
    for p in &pps {
        v.extend_from_slice(&(p.len() as u16).to_be_bytes());
        v.extend_from_slice(p);
    }
    Ok(v)
}

impl<W: Write> Fmp4Writer<W> {
    /// `config`: Annex-B SPS and PPS for H.264; ignored for MJPEG.
    pub fn new(mut out: W, p: &VideoParams, rotation: u16, config: &[u8]) -> io::Result<Self> {
        let z = [0u8; 64];
        let ts = TIMESCALE.to_be_bytes();
        let one = 1u32.to_be_bytes();
        let (w, h) = (p.width.to_be_bytes(), p.height.to_be_bytes());

        let mut entry = Vec::new();
        entry.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        entry.extend_from_slice(&z[..16]);
        entry.extend_from_slice(&w);
        entry.extend_from_slice(&h);
        entry.extend_from_slice(&[0, 0x48, 0, 0, 0, 0x48, 0, 0, 0, 0, 0, 0, 0, 1]);
        entry.extend_from_slice(&z[..32]);
        entry.extend_from_slice(&[0, 0x18, 0xff, 0xff]);
        let sample_entry = match p.codec {
            VideoCodec::H264 => bx(b"avc1", &[&entry, &bx(b"avcC", &[&avcc(config)?])]),
            VideoCodec::Mjpeg => bx(b"jpeg", &[&entry]),
        };
        let stbl = bx(b"stbl", &[
            &full(b"stsd", 0, 0, &[&one, &sample_entry]),
            &full(b"stts", 0, 0, &[&z[..4]]),
            &full(b"stsc", 0, 0, &[&z[..4]]),
            &full(b"stsz", 0, 0, &[&z[..8]]),
            &full(b"stco", 0, 0, &[&z[..4]]),
        ]);
        let dinf = bx(b"dinf", &[&full(b"dref", 0, 0, &[&one, &full(b"url ", 0, 1, &[])])]);
        let minf = bx(b"minf", &[&full(b"vmhd", 0, 1, &[&z[..8]]), &dinf, &stbl]);
        let mdia = bx(b"mdia", &[
            &full(b"mdhd", 0, 0, &[&z[..8], &ts, &z[..4], &[0x55, 0xc4, 0, 0]]),
            &full(b"hdlr", 0, 0, &[&z[..4], b"vide", &z[..12], b"SensBridge\0"]),
            &minf,
        ]);
        let tkhd = full(b"tkhd", 0, 3, &[
            &z[..8],
            &one,
            &z[..4 + 4 + 8 + 8],
            &matrix(rotation),
            &[w[0], w[1], 0, 0, h[0], h[1], 0, 0],
        ]);
        let mvhd = full(b"mvhd", 0, 0, &[
            &z[..8],
            &ts,
            &z[..4],
            &[0, 1, 0, 0, 1, 0],
            &z[..10],
            &matrix(0),
            &z[..24],
            &2u32.to_be_bytes(),
        ]);
        let trex = full(b"trex", 0, 0, &[&one, &one, &z[..12]]);
        out.write_all(&bx(b"ftyp", &[b"iso5", &512u32.to_be_bytes(), b"iso5iso6mp41"]))?;
        out.write_all(&bx(b"moov", &[&mvhd, &bx(b"trak", &[&tkhd, &mdia]), &bx(b"mvex", &[&trex])]))?;
        let default_duration = TIMESCALE / p.fps.max(1) as u32;
        Ok(Self {
            out,
            codec: p.codec,
            base_ns: None,
            fragment: 0,
            pending: vec![],
            last_duration: default_duration,
            default_duration,
        })
    }

    /// Append one access unit. The first one must be a keyframe. A fragment is
    /// closed at each keyframe, or after about a second.
    pub fn push(&mut self, timestamp_ns: u64, keyframe: bool, data: &[u8]) -> io::Result<()> {
        let base = *self.base_ns.get_or_insert(timestamp_ns);
        if let Some(first) = self.pending.first() {
            if keyframe || timestamp_ns.saturating_sub(first.timestamp_ns) >= 1_000_000_000 {
                self.write_fragment(Some(timestamp_ns), base)?;
            }
        }
        let data = match self.codec {
            VideoCodec::Mjpeg => data.to_vec(),
            VideoCodec::H264 => {
                let mut v = Vec::with_capacity(data.len() + 16);
                for nal in split_annex_b(data) {
                    // Parameter sets already live in avcC.
                    if !matches!(nal[0] & 0x1f, 7..=9) {
                        v.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                        v.extend_from_slice(nal);
                    }
                }
                v
            }
        };
        if !data.is_empty() {
            self.pending.push(Pending { timestamp_ns, keyframe, data });
        }
        Ok(())
    }

    fn write_fragment(&mut self, next_ns: Option<u64>, base: u64) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        self.fragment += 1;
        let us = |t: u64| t.saturating_sub(base) / 1000;
        let start = us(self.pending[0].timestamp_ns);
        let mut entries = Vec::with_capacity(self.pending.len() * 12);
        for (i, p) in self.pending.iter().enumerate() {
            let next = self.pending.get(i + 1).map(|n| n.timestamp_ns).or(next_ns);
            let dur = match next {
                // Rounded per timestamp, so durations never accumulate error.
                Some(n) => (us(n).saturating_sub(us(p.timestamp_ns))).clamp(1, u32::MAX as u64) as u32,
                None => self.last_duration,
            };
            self.last_duration = if dur > 0 { dur } else { self.default_duration };
            entries.extend_from_slice(&dur.to_be_bytes());
            entries.extend_from_slice(&(p.data.len() as u32).to_be_bytes());
            let flags: u32 = if p.keyframe { 0x0200_0000 } else { 0x0101_0000 };
            entries.extend_from_slice(&flags.to_be_bytes());
        }
        let count = (self.pending.len() as u32).to_be_bytes();
        let build = |offset: u32| {
            // data-offset | sample duration | size | flags
            let trun = full(b"trun", 0, 0x701, &[&count, &offset.to_be_bytes(), &entries]);
            let traf = bx(b"traf", &[
                &full(b"tfhd", 0, 0x2_0000, &[&1u32.to_be_bytes()]),
                &full(b"tfdt", 1, 0, &[&start.to_be_bytes()]),
                &trun,
            ]);
            bx(b"moof", &[&full(b"mfhd", 0, 0, &[&self.fragment.to_be_bytes()]), &traf])
        };
        let moof = build(build(0).len() as u32 + 8);
        let size: usize = self.pending.iter().map(|p| p.data.len()).sum();
        self.out.write_all(&moof)?;
        self.out.write_all(&(size as u32 + 8).to_be_bytes())?;
        self.out.write_all(b"mdat")?;
        for p in self.pending.drain(..) {
            self.out.write_all(&p.data)?;
        }
        Ok(())
    }

    /// Write buffered frames and return the underlying writer.
    pub fn finish(mut self) -> io::Result<W> {
        let base = self.base_ns.unwrap_or(0);
        self.write_fragment(None, base)?;
        Ok(self.out)
    }

    pub fn get_mut(&mut self) -> &mut W {
        &mut self.out
    }
}

/// Length of the intact prefix of an MP4 file: complete top-level boxes, never
/// ending between a `moof` and its `mdat`. `None` if there is no usable header.
pub fn intact_prefix(file: &mut (impl io::Read + io::Seek)) -> io::Result<Option<u64>> {
    use io::SeekFrom;
    let end = file.seek(SeekFrom::End(0))?;
    let (mut pos, mut good, mut has_moov) = (0u64, 0u64, false);
    while pos + 8 <= end {
        file.seek(SeekFrom::Start(pos))?;
        let mut h = [0u8; 16];
        file.read_exact(&mut h[..8])?;
        let mut size = u32::from_be_bytes(h[..4].try_into().expect("4 bytes")) as u64;
        if size == 1 && pos + 16 <= end {
            file.read_exact(&mut h[8..])?;
            size = u64::from_be_bytes(h[8..].try_into().expect("8 bytes"));
        }
        if size < 8 || pos.checked_add(size).is_none_or(|e| e > end) {
            break;
        }
        has_moov |= &h[4..8] == b"moov";
        pos += size;
        if &h[4..8] != b"moof" {
            good = pos;
        }
    }
    Ok(has_moov.then_some(good))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn annex_b_splitting() {
        let d = [0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 0, 1, 0x65, 0, 3];
        assert_eq!(split_annex_b(&d), [&[0x67u8, 1][..], &[0x68, 2], &[0x65, 0, 3]]);
        assert!(split_annex_b(&[1, 2, 3]).is_empty());
        assert!(split_annex_b(&[0, 0, 1]).is_empty());
    }
    #[test]
    fn missing_parameter_sets_are_an_error() {
        let p = VideoParams { codec: VideoCodec::H264, width: 64, height: 64, fps: 30, bitrate_bps: 1 };
        assert!(Fmp4Writer::new(Vec::new(), &p, 0, &[0, 0, 1, 0x65, 1]).is_err());
    }
}
