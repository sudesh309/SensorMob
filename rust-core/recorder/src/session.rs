//! The writer thread of one recording session. Owns every open file.

use crate::container::{self, Chunk, FrameEntry};
use crate::fmp4::Fmp4Writer;
use crate::manifest::{write_atomic, ClockRecord, FileRecord, Manifest, SessionStatus, StreamRecord, MARKER, SUMS};
use crate::{RecorderError, StoragePolicy, StorageProbe, StreamInfo, StreamKey, StreamMedia};
use sb_buffer::BoundedQueue;
use sb_protocol::{ClockDomain, DeviceKind, Sample, SampleBatch, SequenceTracker, VideoParams};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const MAX_BATCH: usize = 256;
const TICK: Duration = Duration::from_millis(250);
const FLUSH_AFTER: Duration = Duration::from_secs(1);
const FRAME_INDEX_BATCH: usize = 64;

pub(crate) enum Payload {
    Samples(SampleBatch),
    Sample(Sample),
    Frame { sequence: u64, timestamp_ns: u64, keyframe: bool, data: Vec<u8> },
    Sound { sequence: u64, timestamp_ns: u64, block: Arc<Vec<u8>> },
    /// Codec configuration valid for the following frames.
    VideoConfig { params: VideoParams, rotation: u16, config: Vec<u8> },
}

pub(crate) struct Item {
    pub info: Arc<StreamInfo>,
    pub payload: Payload,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LiveStream {
    pub records: u64,
    pub bytes: u64,
    pub dropped: u64,
    pub error: Option<String>,
}

#[derive(Default)]
pub(crate) struct Live {
    pub streams: BTreeMap<StreamKey, LiveStream>,
    pub keyframes_wanted: BTreeSet<StreamKey>,
    pub external: BTreeMap<StreamKey, Vec<PathBuf>>,
    pub clocks: Vec<ClockRecord>,
    pub video_suspended: bool,
    pub error: Option<String>,
    /// Set once by the writer when it is done.
    pub outcome: Option<SessionStatus>,
    pub finalizing: bool,
}

/// State shared between the offering side and the writer.
#[derive(Default)]
pub(crate) struct Shared(Mutex<Live>);

impl Shared {
    pub fn lock(&self) -> MutexGuard<'_, Live> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Counts and hashes everything written, so finalizing never re-reads data.
struct HashFile {
    f: BufWriter<File>,
    sha: Sha256,
    bytes: u64,
    path: PathBuf,
}

impl HashFile {
    fn create(path: PathBuf) -> io::Result<Self> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        Ok(Self { f: BufWriter::with_capacity(64 * 1024, f), sha: Sha256::new(), bytes: 0, path })
    }
    fn sync(&mut self) -> io::Result<()> {
        self.f.flush()?;
        self.f.get_ref().sync_data()
    }
    fn close(mut self, root: &Path) -> io::Result<FileRecord> {
        self.sync()?;
        Ok(FileRecord { path: relative(root, &self.path), bytes: self.bytes, sha256: hex(&self.sha.finalize()) })
    }
}

impl Write for HashFile {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = self.f.write(b)?;
        self.sha.update(&b[..n]);
        self.bytes += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.f.flush()
    }
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub(crate) fn relative(root: &Path, p: &Path) -> String {
    let rel = p.strip_prefix(root).unwrap_or(p);
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

pub(crate) fn hash_file(path: &Path) -> io::Result<(u64, String)> {
    let (mut f, mut sha, mut n) = (File::open(path)?, Sha256::new(), 0u64);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        match f.read(&mut buf)? {
            0 => return Ok((n, hex(&sha.finalize()))),
            k => {
                sha.update(&buf[..k]);
                n += k as u64;
            }
        }
    }
}

fn slug(s: &str) -> String {
    let words: Vec<String> = s
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    words.join("_").chars().take(40).collect()
}

/// Directory of a stream relative to the session. Device names are untrusted
/// and therefore never used in paths; only IDs and sanitized slugs are.
pub(crate) fn stream_dir(info: &StreamInfo) -> String {
    let leaf = match (&info.media, info.device_kind, info.clock) {
        (StreamMedia::Video(_), _, _) => "camera",
        _ if info.is_sound() => "microphone",
        (_, DeviceKind::ArduinoUnoQ, ClockDomain::McuUptime) => "stm32_sensors",
        (_, DeviceKind::ArduinoUnoQ, _) => "linux_sensors",
        _ => "sensors",
    };
    format!("devices/{}/{}/{leaf}", info.device_kind.dir_name(), info.key.device_id.short())
}

pub(crate) fn stream_file_stem(info: &StreamInfo) -> String {
    match &info.media {
        StreamMedia::Sensor(d) => format!("{}_{:05}_{}", if d.is_sound() { "sound" } else { "sensor" }, info.key.stream_id.0, slug(&d.name)),
        StreamMedia::Video(_) => format!("camera_{}", info.key.stream_id.0 & !sb_protocol::CAMERA_STREAM_BASE),
    }
}

struct SensorSink {
    file: HashFile,
    batch: Option<SampleBatch>,
    batch_since: Instant,
    /// (offset, first sequence, first timestamp, count) per chunk.
    index: Vec<(u64, u64, u64, u32)>,
}

impl SensorSink {
    fn push(&mut self, s: Sample) -> Result<(), RecorderError> {
        let rejected = match &mut self.batch {
            Some(b) if b.len() < MAX_BATCH => b.try_push(s).err(),
            _ => Some(s),
        };
        if let Some(s) = rejected {
            self.flush_batch()?;
            self.batch = Some(SampleBatch::new(s).map_err(|_| RecorderError::Corrupt("sample shape"))?);
            self.batch_since = Instant::now();
        }
        Ok(())
    }
    fn flush_batch(&mut self) -> io::Result<()> {
        if let Some(b) = self.batch.take() {
            self.index.push((self.file.bytes, b.first().sequence, b.first().timestamp_ns, b.len() as u32));
            self.file.write_all(&Chunk::samples(&b).encode())?;
        }
        Ok(())
    }
}

struct SoundSink {
    file: HashFile,
    /// Like that of a sensor, but with an entry for only one block per second.
    index: Vec<(u64, u64, u64, u32)>,
}

impl SoundSink {
    fn push(&mut self, sequence: u64, timestamp_ns: u64, block: Vec<u8>) -> io::Result<()> {
        if self.index.last().is_none_or(|l| timestamp_ns.abs_diff(l.2) >= 1_000_000_000) {
            self.index.push((self.file.bytes, sequence, timestamp_ns, 1));
        }
        self.file.write_all(&Chunk::sound(sequence, timestamp_ns, block).encode())
    }
}

struct VideoSink {
    mp4: Option<Fmp4Writer<HashFile>>,
    segment: u8,
    /// Written by the platform muxer; only the frame index is ours.
    external: bool,
    config: Option<(VideoParams, u16, Vec<u8>)>,
    index: HashFile,
    entries: Vec<FrameEntry>,
    need_sync: bool,
    last_seq: Option<u64>,
}

enum Sink {
    Sensor(Box<SensorSink>),
    Sound(Box<SoundSink>),
    Video(Box<VideoSink>),
}

struct StreamWriter {
    record: StreamRecord,
    seen: SequenceTracker,
    instance_id: u64,
    /// Losses counted before the producer last restarted.
    missing_before: u64,
    sink: Option<Sink>,
}

pub(crate) struct SessionWriter {
    pub dir: PathBuf,
    pub manifest: Manifest,
    pub queue: Arc<BoundedQueue<Item>>,
    pub shared: Arc<Shared>,
    pub probe: Arc<dyn StorageProbe>,
    pub wall_clock: fn() -> u64,
}

enum End {
    Requested,
    StorageLow,
}

impl SessionWriter {
    /// Create the directory skeleton and the initial manifest.
    pub fn prepare(dir: &Path, manifest: &Manifest) -> Result<(), RecorderError> {
        for d in ["devices", "indexes", "checksums", "recovery"] {
            std::fs::create_dir_all(dir.join(d))?;
        }
        write_atomic(&dir.join(MARKER), b"")?;
        manifest.store(dir)?;
        Ok(())
    }

    pub fn run(mut self) {
        let mut streams: BTreeMap<StreamKey, StreamWriter> = BTreeMap::new();
        let end = self.pump(&mut streams);
        self.shared.lock().finalizing = true;
        if matches!(end, End::StorageLow) {
            // Stop accepting, but still write what was accepted before.
            self.queue.close();
            while let Some(i) = self.queue.try_pop() {
                self.write(&mut streams, i);
            }
        }
        let status = match self.finalize(streams, &end) {
            Ok(s) => s,
            Err(e) => {
                let mut l = self.shared.lock();
                l.error = Some(format!("finalizing failed: {e}; the session will be recovered on next start"));
                SessionStatus::Recording
            }
        };
        self.shared.lock().outcome = Some(status);
    }

    fn pump(&mut self, streams: &mut BTreeMap<StreamKey, StreamWriter>) -> End {
        let sync_every = Duration::from_millis(self.manifest.config.sync_interval_ms as u64);
        let (mut next_tick, mut next_sync) = (Instant::now(), Instant::now() + sync_every);
        loop {
            let item = self.queue.pop(TICK);
            let drained = item.is_none() && self.queue.is_drained();
            if let Some(i) = item {
                self.write(streams, i);
            }
            if drained {
                return End::Requested;
            }
            let now = Instant::now();
            if now >= next_tick {
                next_tick = now + TICK;
                if self.storage_exhausted() {
                    return End::StorageLow;
                }
                let sync = now >= next_sync;
                if sync {
                    next_sync = now + sync_every;
                }
                for (k, s) in streams.iter_mut() {
                    let r = s.tick(sync);
                    self.note_result(*k, s, r);
                }
            }
        }
    }

    /// Applies the storage policy; true means the session must end.
    fn storage_exhausted(&mut self) -> bool {
        let c = &self.manifest.config;
        let free = match self.probe.free_bytes(&self.dir) {
            Ok(f) => f,
            Err(e) => {
                self.shared.lock().error = Some(format!("free space unknown: {e}"));
                return false;
            }
        };
        let mut l = self.shared.lock();
        match c.storage_policy {
            StoragePolicy::Stop if free < c.min_free_bytes => {}
            StoragePolicy::DropVideoFirst if free < c.min_free_bytes / 2 => {}
            StoragePolicy::DropVideoFirst => {
                let suspend = free < c.min_free_bytes;
                if suspend && !l.video_suspended {
                    l.error = Some(format!("storage low ({free} bytes free): video recording suspended"));
                }
                l.video_suspended = suspend;
                return false;
            }
            _ => return false,
        }
        l.error = Some(format!("storage low ({free} bytes free): recording stopped"));
        true
    }

    fn write(&mut self, streams: &mut BTreeMap<StreamKey, StreamWriter>, item: Item) {
        let key = item.info.key;
        let s = streams.entry(key).or_insert_with(|| {
            let mut w = StreamWriter::new(&item.info);
            match self.open_sink(&item.info) {
                Ok(sink) => w.sink = Some(sink),
                Err(e) => w.record.error = Some(e.to_string()),
            }
            w
        });
        if s.sink.is_none() {
            // Failed earlier: the data is lost and must be visible as such.
            if !matches!(item.payload, Payload::VideoConfig { .. }) {
                self.shared.lock().streams.entry(key).or_default().dropped += item.payload.records();
            }
            self.publish(key, s);
            return;
        }
        let external_segment = {
            let mut l = self.shared.lock();
            if l.video_suspended && item.info.is_video() && matches!(item.payload, Payload::Frame { .. }) {
                l.streams.entry(key).or_default().dropped += 1;
                return;
            }
            l.external.get(&key).map_or(0, |p| p.len().saturating_sub(1)) as u8
        };
        if s.instance_id != item.info.instance_id {
            s.new_instance(item.info.instance_id);
        }
        let r = s.write(item.payload, &self.dir, external_segment);
        if matches!(&s.sink, Some(Sink::Video(v)) if v.need_sync && v.last_seq.is_some()) {
            self.shared.lock().keyframes_wanted.insert(key);
        }
        self.note_result(key, s, r);
    }

    fn note_result(&self, key: StreamKey, s: &mut StreamWriter, r: Result<(), RecorderError>) {
        if let Err(e) = r {
            s.record.error = Some(e.to_string());
            s.sink = None;
            self.shared.lock().error = Some(format!("stream {}: {e}", key.stream_id));
        }
        self.publish(key, s);
    }

    fn publish(&self, key: StreamKey, s: &StreamWriter) {
        let mut l = self.shared.lock();
        let e = l.streams.entry(key).or_default();
        e.records = s.record.records;
        e.bytes = s.bytes();
        e.error.clone_from(&s.record.error);
    }

    fn open_sink(&self, info: &StreamInfo) -> Result<Sink, RecorderError> {
        let stem = stream_file_stem(info);
        let meta = serde_json::to_vec(&serde_json::json!({
            "session": self.manifest.session,
            "format_version": info.container_version(),
            "recorder_device": self.manifest.recorder_device,
            "stream": info,
        }))?;
        let open = |p: PathBuf| -> Result<HashFile, RecorderError> {
            let mut f = HashFile::create(p)?;
            container::write_file_header(&mut f, info.container_version(), &meta)?;
            Ok(f)
        };
        Ok(match info.media {
            _ if info.is_sound() => {
                Sink::Sound(Box::new(SoundSink { file: open(self.dir.join(stream_dir(info)).join(format!("{stem}.sbr")))?, index: vec![] }))
            }
            StreamMedia::Sensor(_) => Sink::Sensor(Box::new(SensorSink {
                file: open(self.dir.join(stream_dir(info)).join(format!("{stem}.sbr")))?,
                batch: None,
                batch_since: Instant::now(),
                index: vec![],
            })),
            StreamMedia::Video(_) => Sink::Video(Box::new(VideoSink {
                mp4: None,
                segment: 0,
                external: self.manifest.config.external_local_video && info.origin == crate::Origin::Local,
                config: None,
                index: open(self.dir.join("indexes").join(format!("{}_{stem}.frames.sbr", info.key.device_id.short())))?,
                entries: vec![],
                need_sync: true,
                last_seq: None,
            })),
        })
    }

    fn finalize(&mut self, streams: BTreeMap<StreamKey, StreamWriter>, end: &End) -> Result<SessionStatus, RecorderError> {
        let mut sums: Vec<FileRecord> = Vec::new();
        let mut records = Vec::new();
        let (live, external, clocks) = {
            let l = self.shared.lock();
            (l.streams.clone(), l.external.clone(), l.clocks.clone())
        };
        let mut lossy = false;
        for (key, s) in streams {
            let ext = external.get(&key).cloned().unwrap_or_default();
            let (mut rec, extra) = s.finish(&self.dir, &ext);
            rec.dropped = live.get(&key).map_or(0, |l| l.dropped);
            rec.missing = rec.missing.saturating_sub(rec.dropped);
            lossy |= rec.error.is_some() || rec.dropped > 0;
            self.shared.lock().streams.entry(key).or_default().error.clone_from(&rec.error);
            sums.extend(rec.files.iter().cloned());
            sums.extend(extra);
            records.push(rec);
        }
        let status = match end {
            End::StorageLow => SessionStatus::StoppedStorageLow,
            End::Requested if lossy => SessionStatus::CompleteWithErrors,
            End::Requested => SessionStatus::Complete,
        };
        let m = &mut self.manifest;
        m.streams = records;
        m.clocks = clocks;
        m.ended_unix_ns = Some((self.wall_clock)());
        m.status = status;
        m.notes.extend(self.shared.lock().error.clone());
        seal_session(&self.dir, m, sums)?;
        Ok(status)
    }
}

/// Write manifest and checksum list, then remove the in-progress marker. The
/// marker goes last, so an interruption anywhere is detected and repaired.
pub(crate) fn seal_session(dir: &Path, m: &Manifest, mut sums: Vec<FileRecord>) -> Result<(), RecorderError> {
    let data = m.store(dir)?;
    sums.push(FileRecord {
        path: crate::manifest::MANIFEST.into(),
        bytes: data.len() as u64,
        sha256: hex(&Sha256::digest(&data)),
    });
    let text: String = sums.iter().map(|f| format!("{}  {}\n", f.sha256, f.path)).collect();
    write_atomic(&dir.join(SUMS), text.as_bytes())?;
    std::fs::remove_file(dir.join(MARKER)).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) })?;
    Ok(())
}

impl Payload {
    pub fn records(&self) -> u64 {
        match self {
            Self::Samples(b) => b.len() as u64,
            Self::Sample(_) | Self::Frame { .. } | Self::Sound { .. } => 1,
            Self::VideoConfig { .. } => 0,
        }
    }
    pub fn bytes(&self) -> usize {
        64 + match self {
            Self::Samples(b) => b.len() * (48 + b.first().values.len() * 8),
            Self::Sample(s) => 48 + s.values.len() * 8,
            Self::Frame { data, .. } => data.len(),
            Self::Sound { block, .. } => block.len(),
            Self::VideoConfig { config, .. } => config.len(),
        }
    }
}

impl StreamWriter {
    fn new(info: &StreamInfo) -> Self {
        let sensor = !info.is_video();
        Self {
            record: StreamRecord {
                info: info.clone(),
                format: if sensor { "sbr" } else { "mp4" }.into(),
                format_version: info.container_version().into(),
                files: vec![],
                records: 0,
                first_sequence: None,
                last_sequence: None,
                first_timestamp_ns: None,
                last_timestamp_ns: None,
                missing: 0,
                dropped: 0,
                skipped_before_keyframe: 0,
                error: None,
            },
            seen: SequenceTracker::default(),
            instance_id: info.instance_id,
            missing_before: 0,
            sink: None,
        }
    }

    fn bytes(&self) -> u64 {
        let closed: u64 = self.record.files.iter().map(|f| f.bytes).sum();
        closed
            + match &self.sink {
                Some(Sink::Sensor(s)) => s.file.bytes,
                Some(Sink::Sound(s)) => s.file.bytes,
                Some(Sink::Video(v)) => v.index.bytes,
                None => 0,
            }
    }

    /// The producer restarted: its sequence numbers begin again.
    fn new_instance(&mut self, id: u64) {
        self.instance_id = id;
        self.missing_before += self.seen.missing();
        self.seen = SequenceTracker::default();
        if let Some(Sink::Video(v)) = &mut self.sink {
            v.need_sync = true;
            v.last_seq = None;
        }
    }

    fn account(&mut self, seq: u64, ts: u64) {
        let r = &mut self.record;
        r.records += 1;
        r.first_sequence.get_or_insert(seq);
        r.first_timestamp_ns.get_or_insert(ts);
        r.last_sequence = Some(r.last_sequence.map_or(seq, |l| l.max(seq)));
        r.last_timestamp_ns = Some(r.last_timestamp_ns.map_or(ts, |l| l.max(ts)));
    }

    fn write(&mut self, p: Payload, root: &Path, external_segment: u8) -> Result<(), RecorderError> {
        match p {
            Payload::Sample(s) => self.write_sample(s),
            Payload::Samples(b) => b.into_samples().into_iter().try_for_each(|s| self.write_sample(s)),
            Payload::Sound { sequence, timestamp_ns, block } => {
                let Some(Sink::Sound(sink)) = &mut self.sink else { return Ok(()) };
                if self.seen.observe(sequence).is_new() {
                    sink.push(sequence, timestamp_ns, Arc::unwrap_or_clone(block))?;
                    self.account(sequence, timestamp_ns);
                }
                Ok(())
            }
            Payload::VideoConfig { params, rotation, config } => {
                let Some(Sink::Video(v)) = &mut self.sink else { return Ok(()) };
                let new = (params, rotation, config);
                if v.config.as_ref() != Some(&new) {
                    // A different configuration needs a different MP4 track.
                    v.config = Some(new);
                    v.need_sync = true;
                    self.close_segment(root)?;
                }
                Ok(())
            }
            Payload::Frame { sequence, timestamp_ns, keyframe, data } => {
                self.write_frame(sequence, timestamp_ns, keyframe, &data, root, external_segment)
            }
        }
    }

    fn write_sample(&mut self, s: Sample) -> Result<(), RecorderError> {
        let Some(Sink::Sensor(sink)) = &mut self.sink else { return Ok(()) };
        if !self.seen.observe(s.sequence).is_new() {
            return Ok(());
        }
        let (seq, ts) = (s.sequence, s.timestamp_ns);
        sink.push(s)?;
        self.account(seq, ts);
        Ok(())
    }

    fn write_frame(
        &mut self,
        sequence: u64,
        timestamp_ns: u64,
        keyframe: bool,
        data: &[u8],
        root: &Path,
        external_segment: u8,
    ) -> Result<(), RecorderError> {
        let dir = root.join(stream_dir(&self.record.info));
        let stem = stream_file_stem(&self.record.info);
        let Some(Sink::Video(v)) = &mut self.sink else { return Ok(()) };
        if !self.seen.observe(sequence).is_new() {
            return Ok(());
        }
        if v.last_seq.is_some_and(|l| sequence != l + 1) {
            v.need_sync = true;
        }
        v.last_seq = Some(sequence);
        // The external muxer receives frames from the encoder directly.
        if !v.external {
            if v.need_sync && (!keyframe || v.config.is_none()) {
                self.record.skipped_before_keyframe += 1;
                return Ok(());
            }
            if v.mp4.is_none() {
                let (params, rotation, config) = v.config.as_ref().expect("checked above");
                let f = HashFile::create(dir.join(format!("{stem}_{:03}.mp4", v.segment)))?;
                v.mp4 = Some(Fmp4Writer::new(f, params, *rotation, config)?);
            }
            v.mp4.as_mut().expect("just opened").push(timestamp_ns, keyframe, data)?;
        }
        v.need_sync = false;
        v.entries.push(FrameEntry {
            sequence,
            timestamp_ns,
            size: data.len() as u32,
            keyframe,
            segment: if v.external { external_segment } else { v.segment },
        });
        if v.entries.len() >= FRAME_INDEX_BATCH {
            v.flush_index()?;
        }
        self.account(sequence, timestamp_ns);
        Ok(())
    }

    fn close_segment(&mut self, root: &Path) -> Result<(), RecorderError> {
        if let Some(Sink::Video(v)) = &mut self.sink {
            if let Some(m) = v.mp4.take() {
                self.record.files.push(m.finish()?.close(root)?);
                v.segment = v.segment.checked_add(1).ok_or(RecorderError::Corrupt("too many video segments"))?;
            }
        }
        Ok(())
    }

    fn tick(&mut self, sync: bool) -> Result<(), RecorderError> {
        match &mut self.sink {
            Some(Sink::Sensor(s)) => {
                if s.batch.is_some() && s.batch_since.elapsed() >= FLUSH_AFTER {
                    s.flush_batch()?;
                }
                s.file.flush()?;
                if sync {
                    s.file.sync()?;
                }
            }
            Some(Sink::Sound(s)) => {
                s.file.flush()?;
                if sync {
                    s.file.sync()?;
                }
            }
            Some(Sink::Video(v)) if sync => {
                v.flush_index()?;
                v.index.sync()?;
                if let Some(m) = &mut v.mp4 {
                    m.get_mut().sync()?;
                }
            }
            Some(Sink::Video(_)) | None => {}
        }
        Ok(())
    }

    /// Close files. Errors are recorded per stream so one bad stream cannot
    /// prevent the others from being finalized.
    fn finish(mut self, root: &Path, external: &[PathBuf]) -> (StreamRecord, Vec<FileRecord>) {
        let mut extra = Vec::new();
        let r = self.finish_inner(root, external, &mut extra);
        if let Err(e) = r {
            self.record.error.get_or_insert(e.to_string());
        }
        self.record.missing = self.missing_before + self.seen.missing();
        (self.record, extra)
    }

    fn finish_container(&mut self, root: &Path, file: HashFile, index: &[(u64, u64, u64, u32)], extra: &mut Vec<FileRecord>) -> Result<(), RecorderError> {
        let rec = file.close(root)?;
        let name = format!("{}_{}.idx.json", self.record.info.key.device_id.short(), stream_file_stem(&self.record.info));
        let mut f = HashFile::create(root.join("indexes").join(name))?;
        f.write_all(&serde_json::to_vec(&serde_json::json!({
            "file": rec.path,
            "columns": ["offset", "first_sequence", "first_timestamp_ns", "count"],
            "chunks": index,
        }))?)?;
        extra.push(f.close(root)?);
        self.record.files.push(rec);
        Ok(())
    }

    fn finish_inner(&mut self, root: &Path, external: &[PathBuf], extra: &mut Vec<FileRecord>) -> Result<(), RecorderError> {
        self.close_segment(root)?;
        match self.sink.take() {
            Some(Sink::Sensor(mut s)) => {
                s.flush_batch()?;
                self.finish_container(root, s.file, &s.index, extra)?;
            }
            Some(Sink::Sound(s)) => self.finish_container(root, s.file, &s.index, extra)?,
            Some(Sink::Video(mut v)) => {
                v.flush_index()?;
                extra.push(v.index.close(root)?);
                for p in external {
                    if p.is_file() {
                        File::open(p)?.sync_all()?;
                        let (bytes, sha256) = hash_file(p)?;
                        self.record.files.push(FileRecord { path: relative(root, p), bytes, sha256 });
                    } else {
                        self.record.error.get_or_insert(format!("video file missing: {}", relative(root, p)));
                    }
                }
            }
            None => {}
        }
        Ok(())
    }
}

impl VideoSink {
    fn flush_index(&mut self) -> io::Result<()> {
        if !self.entries.is_empty() {
            self.index.write_all(&Chunk::frames(&self.entries).encode())?;
            self.entries.clear();
        }
        self.index.flush()
    }
}
