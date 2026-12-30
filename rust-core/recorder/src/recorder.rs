use crate::manifest::{ClockRecord, Manifest, SessionStatus, MANIFEST_VERSION};
use crate::session::{stream_dir, stream_file_stem, Item, LiveStream, Payload, SessionWriter, Shared};
use crate::{RecorderError, Selection, StoragePolicy, StorageProbe, StreamInfo, StreamKey};
use sb_buffer::{BoundedQueue, Overflow, PushOutcome};
use sb_protocol::{DeviceId, Sample, SampleBatch, VideoParams};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecorderConfig {
    /// Memory bound of the recorder queue.
    pub queue_bytes: usize,
    pub queue_items: usize,
    /// Free-space reserve that recording must not consume.
    pub min_free_bytes: u64,
    pub storage_policy: StoragePolicy,
    /// Upper bound for data at risk on power loss.
    pub sync_interval_ms: u32,
    /// Local video files are written by the platform (Android MediaMuxer);
    /// the recorder then only keeps the frame index.
    pub external_local_video: bool,
}

impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            queue_bytes: 32 << 20,
            queue_items: 65_536,
            min_free_bytes: 200 << 20,
            storage_policy: StoragePolicy::Stop,
            sync_interval_ms: 3000,
            external_local_video: false,
        }
    }
}

/// What happened to offered data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// Recording is off, or the stream is not selected. Nothing was kept.
    Ignored,
    Accepted,
    /// Recorder queue full. Counted per stream and reported in the manifest.
    Dropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecorderState {
    #[default]
    Off,
    Recording,
    Finalizing,
    /// The last session ended by itself (storage or I/O failure).
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamStatus {
    pub key: StreamKey,
    pub records: u64,
    pub bytes: u64,
    pub dropped: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct RecorderStatus {
    pub state: RecorderState,
    /// Current session, or the most recent one.
    pub session: Option<String>,
    pub selection: Option<Selection>,
    pub elapsed: Duration,
    pub bytes: u64,
    pub dropped: u64,
    pub streams: Vec<StreamStatus>,
    pub queue_fill_permille: u32,
    pub free_bytes: Option<u64>,
    pub video_suspended: bool,
    pub error: Option<String>,
    /// How the most recent session ended.
    pub outcome: Option<SessionStatus>,
}

struct Active {
    name: String,
    dir: PathBuf,
    queue: Arc<BoundedQueue<Item>>,
    shared: Arc<Shared>,
    selection: Selection,
    started: Instant,
}

struct Ended {
    name: String,
    selection: Selection,
    shared: Arc<Shared>,
    elapsed: Duration,
}

struct Control {
    writer: Option<JoinHandle<()>>,
    finishing: Vec<JoinHandle<()>>,
    last: Option<Ended>,
    last_request: Option<(Selection, RecorderConfig)>,
}

type VideoConfig = (VideoParams, u16, Vec<u8>);

/// Thread-safe recording manager. Starts in the OFF state.
pub struct Recorder {
    root: PathBuf,
    device: DeviceId,
    probe: Arc<dyn StorageProbe>,
    monotonic: Arc<dyn Fn() -> u64 + Send + Sync>,
    /// Fast path: when false, `offer_*` returns before looking at the data.
    on: AtomicBool,
    active: RwLock<Option<Active>>,
    control: Mutex<Control>,
    catalog: RwLock<HashMap<StreamKey, Arc<StreamInfo>>>,
    /// Latest SPS/PPS per video stream: decoder parameters, not image content.
    video: Mutex<HashMap<StreamKey, VideoConfig>>,
}

fn wall_clock() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64)
}

/// Gregorian year of a Unix time (days-to-civil, Howard Hinnant).
fn year_of(unix_ns: u64) -> i64 {
    let z = (unix_ns / 86_400_000_000_000) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    yoe + era * 400 + i64::from((5 * doy + 2) / 153 >= 10)
}

impl Recorder {
    /// `root` is the `recordings/` directory; it is created on first use, not
    /// here, so a recorder that is never started leaves no trace.
    pub fn new(
        root: PathBuf,
        device: DeviceId,
        probe: Arc<dyn StorageProbe>,
        monotonic: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        Self {
            root,
            device,
            probe,
            monotonic,
            on: AtomicBool::new(false),
            active: RwLock::new(None),
            control: Mutex::new(Control { writer: None, finishing: vec![], last: None, last_request: None }),
            catalog: RwLock::default(),
            video: Mutex::default(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn control(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Register or update stream metadata. Allowed while recording is off.
    pub fn describe(&self, info: StreamInfo) {
        self.catalog.write().unwrap_or_else(|e| e.into_inner()).insert(info.key, Arc::new(info));
    }

    pub fn forget(&self, key: &StreamKey) {
        self.catalog.write().unwrap_or_else(|e| e.into_inner()).remove(key);
        self.video.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
    }

    pub fn start(&self, selection: Selection, config: RecorderConfig) -> Result<String, RecorderError> {
        let mut c = self.control();
        {
            let a = self.active.read().unwrap_or_else(|e| e.into_inner());
            if a.as_ref().is_some_and(|a| a.shared.lock().outcome.is_none() && !a.queue.is_drained()) {
                return Err(RecorderError::AlreadyRecording);
            }
        }
        self.retire(&mut c);
        std::fs::create_dir_all(&self.root)?;
        let free = self.probe.free_bytes(&self.root)?;
        if free < config.min_free_bytes {
            return Err(RecorderError::StorageLow { free, required: config.min_free_bytes });
        }
        let now = wall_clock();
        let (name, dir) = self.create_session_dir(year_of(now))?;
        let manifest = Manifest {
            format: "sensbridge-session".into(),
            version: MANIFEST_VERSION,
            session: name.clone(),
            status: SessionStatus::Recording,
            recorder_device: self.device,
            software_version: env!("CARGO_PKG_VERSION").into(),
            selection: selection.clone(),
            config: config.clone(),
            started_unix_ns: now,
            ended_unix_ns: None,
            started_monotonic_ns: (self.monotonic)(),
            clocks: vec![],
            streams: vec![],
            notes: vec![],
        };
        SessionWriter::prepare(&dir, &manifest)?;
        let queue = Arc::new(BoundedQueue::new(config.queue_items, config.queue_bytes, Overflow::RejectNew));
        let shared = Arc::new(Shared::default());
        let w = SessionWriter {
            dir: dir.clone(),
            manifest,
            queue: queue.clone(),
            shared: shared.clone(),
            probe: self.probe.clone(),
            wall_clock,
        };
        c.writer = Some(std::thread::Builder::new().name("sb-recorder".into()).spawn(move || w.run())?);
        c.last_request = Some((selection.clone(), config));
        let a = Active { name: name.clone(), dir, queue, shared, selection, started: Instant::now() };

        // Known decoder parameters first, so the first keyframe is usable.
        let catalog = self.catalog.read().unwrap_or_else(|e| e.into_inner());
        for (key, v) in self.video.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            if let Some(info) = catalog.get(key).filter(|i| a.selection.includes(i)) {
                a.shared.lock().keyframes_wanted.insert(*key);
                Self::enqueue(&a, info, video_config(v));
            }
        }
        drop(catalog);
        *self.active.write().unwrap_or_else(|e| e.into_inner()) = Some(a);
        self.on.store(true, Ordering::Release);
        Ok(name)
    }

    fn create_session_dir(&self, year: i64) -> Result<(String, PathBuf), RecorderError> {
        let prefix = format!("session_{year:04}_");
        let highest = std::fs::read_dir(&self.root)?
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_prefix(&prefix)?.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        for n in highest.saturating_add(1).. {
            let name = format!("{prefix}{n:03}");
            let dir = self.root.join(&name);
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok((name, dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        unreachable!("u32 range exhausted")
    }

    /// Move the active session to "finishing". Taking the write lock waits for
    /// in-flight offers, so nothing is accepted after this returns.
    fn retire(&self, c: &mut Control) -> Option<String> {
        self.on.store(false, Ordering::Release);
        let a = self.active.write().unwrap_or_else(|e| e.into_inner()).take()?;
        a.queue.close();
        c.finishing.extend(c.writer.take());
        c.last = Some(Ended {
            name: a.name.clone(),
            selection: a.selection,
            shared: a.shared,
            elapsed: a.started.elapsed(),
        });
        Some(a.name)
    }

    /// Stop accepting data immediately; queued data is drained and files are
    /// finalized in the background. Use [`Self::wait_finalized`] to wait.
    pub fn stop(&self) -> Result<String, RecorderError> {
        self.retire(&mut self.control()).ok_or(RecorderError::NotRecording)
    }

    /// End the current session and begin a new one with the same request.
    pub fn restart(&self) -> Result<String, RecorderError> {
        let request = {
            let mut c = self.control();
            self.retire(&mut c).ok_or(RecorderError::NotRecording)?;
            c.last_request.clone().expect("set by start")
        };
        self.start(request.0, request.1)
    }

    /// Returns true once every stopped session is finalized on disk.
    pub fn wait_finalized(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            {
                let mut c = self.control();
                let (done, busy) = std::mem::take(&mut c.finishing).into_iter().partition(|h| h.is_finished());
                c.finishing = busy;
                done.into_iter().for_each(|h: JoinHandle<()>| {
                    let _ = h.join();
                });
                if c.finishing.is_empty() {
                    return true;
                }
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn offer(&self, key: StreamKey, make: impl FnOnce() -> Payload) -> Offer {
        if !self.on.load(Ordering::Acquire) {
            return Offer::Ignored;
        }
        let g = self.active.read().unwrap_or_else(|e| e.into_inner());
        let Some(a) = g.as_ref() else { return Offer::Ignored };
        let info = self.catalog.read().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
        let Some(info) = info.filter(|i| a.selection.includes(i)) else {
            return Offer::Ignored;
        };
        Self::enqueue(a, &info, make())
    }

    fn enqueue(a: &Active, info: &Arc<StreamInfo>, payload: Payload) -> Offer {
        let (n, bytes) = (payload.records(), payload.bytes());
        match a.queue.push(Item { info: info.clone(), payload }, bytes) {
            PushOutcome::Queued | PushOutcome::Displaced(_) => Offer::Accepted,
            PushOutcome::Closed => Offer::Ignored,
            PushOutcome::Rejected => {
                a.shared.lock().streams.entry(info.key).or_default().dropped += n;
                Offer::Dropped
            }
        }
    }

    pub fn offer_sample(&self, key: StreamKey, s: &Sample) -> Offer {
        self.offer(key, || Payload::Sample(s.clone()))
    }
    pub fn offer_batch(&self, key: StreamKey, b: &SampleBatch) -> Offer {
        self.offer(key, || Payload::Samples(b.clone()))
    }
    /// `block` is an encoded `SoundBlock`.
    pub fn offer_sound(&self, key: StreamKey, sequence: u64, timestamp_ns: u64, block: &Arc<Vec<u8>>) -> Offer {
        self.offer(key, || Payload::Sound { sequence, timestamp_ns, block: block.clone() })
    }
    pub fn offer_frame(&self, key: StreamKey, sequence: u64, timestamp_ns: u64, keyframe: bool, data: &[u8]) -> Offer {
        self.offer(key, || Payload::Frame { sequence, timestamp_ns, keyframe, data: data.to_vec() })
    }
    /// Remember decoder parameters (memory only) and forward them if recording.
    pub fn offer_video_config(&self, key: StreamKey, params: VideoParams, rotation: u16, config: &[u8]) -> Offer {
        let v = (params, rotation, config.to_vec());
        self.video.lock().unwrap_or_else(|e| e.into_inner()).insert(key, v.clone());
        self.offer(key, || video_config(&v))
    }

    pub fn set_clocks(&self, clocks: Vec<ClockRecord>) {
        if let Some(a) = self.active.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
            a.shared.lock().clocks = clocks;
        }
    }

    /// Video streams that cannot be recorded until a keyframe arrives.
    pub fn take_keyframe_requests(&self) -> Vec<StreamKey> {
        let g = self.active.read().unwrap_or_else(|e| e.into_inner());
        g.as_ref().map_or(vec![], |a| std::mem::take(&mut a.shared.lock().keyframes_wanted).into_iter().collect())
    }

    /// Path for the next video segment written by the platform muxer. The
    /// caller must finish the file before calling [`Self::stop`].
    pub fn external_video_path(&self, key: StreamKey) -> Result<PathBuf, RecorderError> {
        let g = self.active.read().unwrap_or_else(|e| e.into_inner());
        let a = g.as_ref().ok_or(RecorderError::NotRecording)?;
        let info = self.catalog.read().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
        let info = info.filter(|i| a.selection.includes(i)).ok_or(RecorderError::NotRecording)?;
        let dir = a.dir.join(stream_dir(&info));
        std::fs::create_dir_all(&dir)?;
        let mut l = a.shared.lock();
        let list = l.external.entry(key).or_default();
        let p = dir.join(format!("{}_{:03}.mp4", stream_file_stem(&info), list.len()));
        list.push(p.clone());
        Ok(p)
    }

    pub fn status(&self) -> RecorderStatus {
        let g = self.active.read().unwrap_or_else(|e| e.into_inner());
        let free_bytes = self.probe.free_bytes(if self.root.exists() {
            &self.root
        } else {
            self.root.parent().unwrap_or(&self.root)
        });
        let mut out = RecorderStatus { free_bytes: free_bytes.ok(), ..Default::default() };
        let mut fill = |name: &str, sel: &Selection, shared: &Shared| {
            let l = shared.lock();
            out.session = Some(name.into());
            out.selection = Some(sel.clone());
            out.streams = l.streams.iter().map(|(k, s): (&StreamKey, &LiveStream)| StreamStatus {
                key: *k,
                records: s.records,
                bytes: s.bytes,
                dropped: s.dropped,
                error: s.error.clone(),
            }).collect();
            out.bytes = out.streams.iter().map(|s| s.bytes).sum();
            out.dropped = out.streams.iter().map(|s| s.dropped).sum();
            out.video_suspended = l.video_suspended;
            out.error.clone_from(&l.error);
            out.outcome = l.outcome;
            l.finalizing
        };
        if let Some(a) = g.as_ref() {
            let finalizing = fill(&a.name, &a.selection, &a.shared);
            let q = a.queue.stats();
            out.queue_fill_permille = (q.bytes as u64 * 1000 / q.capacity_bytes as u64) as u32;
            out.elapsed = a.started.elapsed();
            // Still "active" yet finished: the writer ended on its own.
            out.state = match (out.outcome, finalizing) {
                (Some(_), _) => RecorderState::Failed,
                (None, true) => RecorderState::Finalizing,
                (None, false) => RecorderState::Recording,
            };
            return out;
        }
        drop(g);
        if let Some(l) = &self.control().last {
            fill(&l.name, &l.selection, &l.shared);
            out.elapsed = l.elapsed;
            out.state = match out.outcome {
                None => RecorderState::Finalizing,
                Some(SessionStatus::Recording) => RecorderState::Failed,
                Some(_) => RecorderState::Off,
            };
        }
        out
    }

    /// Name of the session currently open for writing, if any.
    pub fn active_session(&self) -> Option<String> {
        self.active.read().unwrap_or_else(|e| e.into_inner()).as_ref().map(|a| a.name.clone())
    }
}

fn video_config((params, rotation, config): &VideoConfig) -> Payload {
    Payload::VideoConfig { params: *params, rotation: *rotation, config: config.clone() }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.stop();
        self.wait_finalized(Duration::from_secs(10));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn civil_year() {
        let y = |secs: u64| super::year_of(secs * 1_000_000_000);
        assert_eq!((y(0), y(1_767_225_599), y(1_767_225_600)), (1970, 2025, 2026));
        assert_eq!((y(951_782_400), y(4_102_444_800)), (2000, 2100));
    }
}
