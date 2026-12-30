//! Reading finished recordings: CSV and WAV export, and reduced series for charts.

use crate::container::{Chunk, ChunkKind, ContainerReader};
use crate::manifest::{ClockRecord, Manifest, StreamRecord};
use crate::verify::session_path;
use crate::{RecorderError, StreamKey, StreamMedia};
use sb_protocol::{Sample, SampleValues, SensorDescriptor, SoundBlock, ACCURACY_UNKNOWN};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Everything with single readings: neither video nor sound.
fn sensor(s: &StreamRecord) -> Option<&SensorDescriptor> {
    match &s.info.media {
        StreamMedia::Sensor(d) if !d.is_sound() => Some(d),
        _ => None,
    }
}

fn for_each_chunk(dir: &Path, s: &StreamRecord, mut f: impl FnMut(Chunk) -> Result<(), RecorderError>) -> Result<(), RecorderError> {
    for file in s.files.iter().filter(|f| f.path.ends_with(".sbr")) {
        if file.path.split('/').any(|c| c == ".." || c.is_empty()) {
            return Err(RecorderError::Corrupt("path escapes the session"));
        }
        let mut r = ContainerReader::open(BufReader::new(File::open(dir.join(&file.path))?))?;
        while let Some(c) = r.next_chunk()? {
            f(c)?;
        }
    }
    Ok(())
}

fn for_each_sample(dir: &Path, s: &StreamRecord, mut f: impl FnMut(&Sample) -> Result<(), RecorderError>) -> Result<(), RecorderError> {
    for_each_chunk(dir, s, |c| if c.kind == ChunkKind::Samples { c.decode_samples()?.samples().iter().try_for_each(&mut f) } else { Ok(()) })
}

/// Text from other devices: quoted, and never a spreadsheet formula.
fn cell(s: &str) -> String {
    let guard = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
    format!("\"{guard}{}\"", s.replace('"', "\"\""))
}

/// Write one CSV file per sensor into `out` and return their paths.
///
/// `timestamp_ns` is the original acquisition time. `recorder_time_ns` is the
/// same instant on the recording device's clock, empty when the relation
/// between the two clocks was not measured.
pub fn export_csv(root: &Path, session: &str, out: &Path) -> Result<Vec<PathBuf>, RecorderError> {
    let dir = session_path(root, session)?;
    let m = Manifest::load(&dir)?;
    std::fs::create_dir_all(out)?;
    let mut written = Vec::new();
    for s in &m.streams {
        let Some(d) = sensor(s) else { continue };
        let path = out.join(format!("{session}_{}_{}.csv", s.info.key.device_id.short(), s.info.key.stream_id));
        let mut w = BufWriter::new(File::create(&path)?);
        let unit = if d.unit.is_empty() { String::new() } else { format!(" [{}]", d.unit) };
        let columns: Vec<_> = d.channels.iter().map(|c| cell(&format!("{c}{unit}"))).collect();
        writeln!(w, "sequence,timestamp_ns,recorder_time_ns,accuracy,{}", columns.join(","))?;
        let clock = clock(&m, s);
        for_each_sample(&dir, s, |x| {
            let local = clock.map(|c| (x.timestamp_ns as i128 - c.offset_ns as i128).to_string()).unwrap_or_default();
            let accuracy = if x.accuracy == ACCURACY_UNKNOWN { String::new() } else { x.accuracy.to_string() };
            write!(w, "{},{},{local},{accuracy}", x.sequence, x.timestamp_ns)?;
            match &x.values {
                SampleValues::F32(v) => v.iter().try_for_each(|v| write!(w, ",{v}"))?,
                SampleValues::F64(v) => v.iter().try_for_each(|v| write!(w, ",{v}"))?,
                SampleValues::I32(v) => v.iter().try_for_each(|v| write!(w, ",{v}"))?,
                SampleValues::I64(v) => v.iter().try_for_each(|v| write!(w, ",{v}"))?,
            }
            Ok(writeln!(w)?)
        })?;
        w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        written.push(path);
    }
    Ok(written)
}

fn clock<'a>(m: &'a Manifest, s: &StreamRecord) -> Option<&'a ClockRecord> {
    m.clocks.iter().find(|c| c.device_id == s.info.key.device_id && c.domain == s.info.clock)
}

/// For charts, at most about `max_points`: of a sensor evenly picked samples,
/// so that peaks between them are not visible; of a microphone the level per
/// channel in dB relative to full scale, over all of its sound.
pub fn load_series(root: &Path, session: &str, key: StreamKey, max_points: usize) -> Result<Vec<Sample>, RecorderError> {
    let dir = session_path(root, session)?;
    let m = Manifest::load(&dir)?;
    let s = m.streams.iter().find(|s| s.info.key == key && !s.info.is_video()).ok_or(RecorderError::Corrupt("no such sensor stream"))?;
    let step = s.records.div_ceil(max_points.max(1) as u64).max(1);
    if s.info.is_sound() {
        return load_levels(&dir, s, step);
    }
    let (mut n, mut out) = (0, Vec::new());
    for_each_sample(&dir, s, |x| {
        if n % step == 0 {
            out.push(x.clone());
        }
        n += 1;
        Ok(())
    })?;
    Ok(out)
}

/// Level of a sound with the given sum of squares, in dB relative to full
/// scale. Digital silence has no finite level; -120 is below any real signal.
pub fn level_db(squares: f64, values: usize) -> f64 {
    let rms = (squares / values.max(1) as f64).sqrt() / 32768.0;
    (20.0 * rms.log10()).max(-120.0)
}

fn load_levels(dir: &Path, s: &StreamRecord, step: u64) -> Result<Vec<Sample>, RecorderError> {
    let mut out = Vec::new();
    // First sequence and time, blocks, frames, and the squares per channel.
    let mut group: Option<(u64, u64, u64, usize, Vec<f64>)> = None;
    let mut close = |g: Option<(u64, u64, u64, usize, Vec<f64>)>| {
        if let Some((sequence, timestamp_ns, _, frames, sq)) = g {
            let values = SampleValues::F64(sq.iter().map(|s| level_db(*s, frames)).collect());
            out.push(Sample { sequence, timestamp_ns, accuracy: ACCURACY_UNKNOWN, values });
        }
    };
    for_each_chunk(dir, s, |c| {
        let b = c.decode_sound()?;
        let ch = b.channels as usize;
        if group.as_ref().is_some_and(|g| g.2 >= step || g.4.len() != ch) {
            close(group.take());
        }
        let g = group.get_or_insert_with(|| (c.first_sequence, c.first_timestamp_ns, 0, 0, vec![0.0; ch]));
        g.2 += 1;
        g.3 += b.frames();
        b.pcm.iter().enumerate().for_each(|(i, v)| g.4[i % ch] += f64::from(*v).powi(2));
        Ok(())
    })?;
    close(group);
    Ok(out)
}

/// One exported sound file.
#[derive(Debug, Clone, PartialEq)]
pub struct WavFile {
    pub path: PathBuf,
    pub stream: StreamKey,
    /// Acquisition time of the first frame in the source's clock.
    pub started_ns: u64,
    pub rate_hz: u32,
    pub frames: u64,
    /// Frames that are silent only because their sound was lost.
    pub filled_frames: u64,
}

/// Header of a WAV file with 16-bit PCM. Use `u32::MAX` for a stream whose
/// length is not known.
pub fn wav_header(rate_hz: u32, channels: u8, data_bytes: u32) -> [u8; 44] {
    let (ch, width) = (channels as u32, channels as u32 * 2);
    let mut h = [0; 44];
    h[..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&data_bytes.saturating_add(36).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    for (i, v) in [16, 1 | ch << 16, rate_hz, rate_hz * width, width | 16 << 16].iter().enumerate() {
        h[16 + i * 4..20 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    h[36..40].copy_from_slice(b"data");
    h[40..].copy_from_slice(&data_bytes.to_le_bytes());
    h
}

/// A longer gap ends the file instead of being filled with silence.
const MAX_FILL_SECONDS: u64 = 60;
/// Sizes in a WAV header are 32-bit numbers.
const MAX_WAV_BYTES: u64 = 4_000_000_000;
/// Datagrams can arrive this many blocks late.
const REORDER: usize = 128;

struct Wav {
    w: BufWriter<File>,
    file: WavFile,
    take: u32,
    channels: u8,
    /// Position after the last frame written.
    next: u64,
}

impl Wav {
    fn continues(&self, b: &SoundBlock) -> bool {
        // Positions run backwards only if the source itself was restarted.
        let Some(gap) = b.first_frame.checked_sub(self.next) else { return false };
        let bytes = (self.file.frames + gap + b.frames() as u64) * self.channels as u64 * 2;
        (self.take, self.file.rate_hz, self.channels) == (b.take, b.rate_hz, b.channels) && gap <= MAX_FILL_SECONDS * self.file.rate_hz as u64 && bytes < MAX_WAV_BYTES
    }
    fn push(&mut self, b: &SoundBlock) -> std::io::Result<()> {
        let gap = b.first_frame - self.next;
        std::io::copy(&mut std::io::Read::take(std::io::repeat(0), gap * self.channels as u64 * 2), &mut self.w)?;
        b.pcm.iter().try_for_each(|v| self.w.write_all(&v.to_le_bytes()))?;
        self.file.filled_frames += gap;
        self.file.frames += gap + b.frames() as u64;
        self.next = b.first_frame + b.frames() as u64;
        Ok(())
    }
    fn finish(mut self) -> std::io::Result<WavFile> {
        self.w.seek(SeekFrom::Start(0))?;
        let bytes = self.file.frames * self.channels as u64 * 2;
        self.w.write_all(&wav_header(self.file.rate_hz, self.channels, bytes as u32))?;
        self.w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        Ok(self.file)
    }
}

/// Write the sound of a recording, or of one of its streams, as WAV files into
/// `out`: one per start of a microphone. Lost sound becomes silence of the same
/// length, so that the rest stays in time; `filled_frames` says how much.
pub fn export_wav(root: &Path, session: &str, stream: Option<StreamKey>, out: &Path) -> Result<Vec<WavFile>, RecorderError> {
    let dir = session_path(root, session)?;
    let m = Manifest::load(&dir)?;
    std::fs::create_dir_all(out)?;
    let mut done = Vec::new();
    for s in m.streams.iter().filter(|s| s.info.is_sound() && stream.is_none_or(|k| k == s.info.key)) {
        let (mut wav, mut n): (Option<Wav>, u32) = (None, 0);
        let mut write = |ts: u64, b: SoundBlock| -> Result<(), RecorderError> {
            if !wav.as_ref().is_some_and(|w| w.continues(&b)) {
                if let Some(w) = wav.take() {
                    done.push(w.finish()?);
                }
                n += 1;
                let path = out.join(format!("{session}_{}_{}_{n:03}.wav", s.info.key.device_id.short(), s.info.key.stream_id));
                let file = WavFile { path, stream: s.info.key, started_ns: ts, rate_hz: b.rate_hz, frames: 0, filled_frames: 0 };
                let mut w = BufWriter::new(File::create(&file.path)?);
                w.write_all(&[0; 44])?;
                wav = Some(Wav { w, file, take: b.take, channels: b.channels, next: b.first_frame });
            }
            Ok(wav.as_mut().expect("just opened").push(&b)?)
        };
        let mut waiting = BTreeMap::new();
        for_each_chunk(&dir, s, |c| {
            // The source was restarted: its numbers begin again.
            if waiting.last_key_value().is_some_and(|(last, _)| c.first_sequence.saturating_add(REORDER as u64) < *last) {
                std::mem::take(&mut waiting).into_values().try_for_each(|(ts, b)| write(ts, b))?;
            }
            waiting.insert(c.first_sequence, (c.first_timestamp_ns, c.decode_sound()?));
            if waiting.len() > REORDER {
                let (_, (ts, b)) = waiting.pop_first().expect("not empty");
                write(ts, b)?;
            }
            Ok(())
        })?;
        waiting.into_values().try_for_each(|(ts, b)| write(ts, b))?;
        if let Some(w) = wav {
            done.push(w.finish()?);
        }
    }
    Ok(done)
}
