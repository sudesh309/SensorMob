//! The SensBridge core as seen from Kotlin.
//!
//! Functions documented as blocking must not be called on the main thread.
//! Callbacks arrive on core threads and must return quickly.

mod links;
mod types;

pub use links::*;
pub use types::*;

use sb_buffer::{BoundedQueue, Overflow, PushOutcome};
use sb_core::*;
use sb_protocol as p;
use sb_protocol::{DeviceId, SampleBatch, SampleValues, SensorId, StreamId, StreamSpec};
use sb_recorder as rec;
use sb_transport::{connect_tcp, discovery, Link, LinkProvider};
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

uniffi::setup_scaffolding!();

#[derive(Debug, Clone, PartialEq, thiserror::Error, uniffi::Error)]
pub enum SensBridgeError {
    /// The code is wrong or expired, or the device is not open for pairing.
    #[error("pairing or authentication failed: {reason}")]
    Authentication { reason: String },
    #[error("not paired")]
    NotPaired,
    #[error("not connected")]
    NotConnected,
    #[error("network: {reason}")]
    Network { reason: String },
    #[error("storage: {reason}")]
    Storage { reason: String },
    #[error("{reason}")]
    Invalid { reason: String },
}
type Res<T> = Result<T, SensBridgeError>;

fn invalid(m: impl ToString) -> SensBridgeError {
    SensBridgeError::Invalid { reason: m.to_string() }
}

impl From<CoreError> for SensBridgeError {
    fn from(e: CoreError) -> Self {
        let reason = e.to_string();
        match e {
            CoreError::Crypto(_) | CoreError::Refused | CoreError::WrongDevice { .. } => Self::Authentication { reason },
            CoreError::NotPaired(_) => Self::NotPaired,
            CoreError::NotConnected(_) => Self::NotConnected,
            CoreError::Io(_) => Self::Network { reason },
            CoreError::Recorder(_) => Self::Storage { reason },
            _ => Self::Invalid { reason },
        }
    }
}
impl From<rec::RecorderError> for SensBridgeError {
    fn from(e: rec::RecorderError) -> Self {
        Self::Storage { reason: e.to_string() }
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error, uniffi::Error)]
pub enum SensorControlError {
    #[error("{reason}")]
    Failed { reason: String },
}
impl From<uniffi::UnexpectedUniFFICallbackError> for SensorControlError {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed { reason: e.reason.lines().next().unwrap_or_default().into() } // the rest is a stack trace
    }
}

/// Implemented by the app. An exception thrown by a function without a
/// declared error would abort the process, so implementations must not throw.
#[uniffi::export(with_foreign)]
pub trait AppCallbacks: Send + Sync {
    fn on_event(&self, event: AppEvent);
    /// For display. Readings that the app does not take within half a second
    /// are skipped here (never in a recording); see `display_skipped`.
    fn on_samples(&self, device: String, stream: u32, block: SampleBlock);
    fn on_video(&self, packet: VideoPacket);
    /// Start or re-rate (`rate_hz` set) or stop (null) a phone sensor. Return
    /// the rate actually configured, or 0 if the sensor has none.
    fn set_sensor_demand(&self, sensor: u32, rate_hz: Option<f64>) -> Result<f64, SensorControlError>;
}

/// Readings on their way to the screen. The app may be slow to take them (a
/// pause of the garbage collector is enough), and then the network thread, which
/// also serves control messages and the recording, must not wait for it.
struct Display {
    queue: BoundedQueue<(DeviceId, StreamId, SampleBatch, Instant)>,
    skipped: AtomicU64,
}
/// Older readings are of no use on a live display.
const DISPLAY_AGE: Duration = Duration::from_millis(500);

impl Display {
    fn start(app: Arc<dyn AppCallbacks>) -> std::io::Result<Arc<Self>> {
        let d = Arc::new(Self { queue: BoundedQueue::new(1024, 4 << 20, Overflow::RejectNew), skipped: AtomicU64::new(0) });
        let me = d.clone();
        std::thread::Builder::new().name("sb-display".into()).spawn(move || {
            while !me.queue.is_drained() {
                let Some((from, stream, b, queued)) = me.queue.pop(Duration::from_secs(1)) else { continue };
                if queued.elapsed() > DISPLAY_AGE {
                    me.skipped.fetch_add(b.len() as u64, Relaxed);
                } else {
                    app.on_samples(from.to_hex(), stream.0, SampleBlock::new(b.samples()));
                }
            }
        })?;
        Ok(d)
    }
    fn offer(&self, from: DeviceId, stream: StreamId, b: &SampleBatch) {
        let bytes = b.samples().iter().map(|s| 32 + s.values.len() * 8).sum();
        if matches!(self.queue.push((from, stream, b.clone(), Instant::now()), bytes), PushOutcome::Rejected) {
            self.skipped.fetch_add(b.len() as u64, Relaxed);
        }
    }
}

struct Handler {
    app: Arc<dyn AppCallbacks>,
    display: Arc<Display>,
}
impl Drop for Handler {
    fn drop(&mut self) {
        self.display.queue.close();
    }
}
impl NodeHandler for Handler {
    fn on_event(&self, e: Event) {
        self.app.on_event(e.into())
    }
    fn on_samples(&self, from: DeviceId, stream: StreamId, b: &SampleBatch) {
        self.display.offer(from, stream, b)
    }
    fn on_frame(&self, f: IncomingFrame<'_>) {
        self.app.on_video(VideoPacket {
            device: f.from.to_hex(),
            camera: f.stream.0 & !p::CAMERA_STREAM_BASE,
            sequence: f.sequence,
            timestamp_ns: f.timestamp_ns,
            keyframe: f.keyframe,
            discontinuity: f.discontinuity,
            rotation: f.frame.rotation_deg,
            data: f.frame.data.clone(),
        })
    }
    fn set_sensor_demand(&self, s: SensorId, r: Option<f64>) -> Result<f64, String> {
        self.app.set_sensor_demand(s.0, r).map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Settings {
    pub device_name: String,
    pub app_version: String,
    /// Private app directory for the list of paired devices.
    pub state_dir: String,
    pub recordings_dir: String,
    /// Free space that recordings must leave.
    pub keep_free_bytes: u64,
    /// When storage runs low, drop video first instead of stopping at once.
    pub drop_video_first: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
}

struct Tcp(Endpoint);
impl LinkProvider for Tcp {
    fn kind(&self) -> TransportKind {
        TransportKind::Wifi
    }
    fn connect(&self) -> std::io::Result<Link> {
        let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, "no address");
        for a in (self.0.host.as_str(), self.0.port).to_socket_addrs()? {
            match connect_tcp(a, Duration::from_secs(4)) {
                Ok(l) => return Ok(l),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

/// A new secret identity key. Store it encrypted; whoever has it can pose as
/// this phone.
#[uniffi::export]
pub fn generate_identity() -> Res<Vec<u8>> {
    let id = Identity::generate().map_err(CoreError::from)?;
    Ok(id.export_secret().to_vec())
}

/// The clock used for all local timestamps; equals
/// `SystemClock.elapsedRealtimeNanos()` on Android.
#[uniffi::export]
pub fn core_clock_ns() -> u64 {
    now_ns()
}

/// Search the local network. Blocks for `timeout_ms`. `extra_hosts` are asked
/// directly, for networks that filter broadcasts.
#[uniffi::export]
pub fn discover(timeout_ms: u32, extra_hosts: Vec<String>) -> Res<Vec<FoundDevice>> {
    let mut to = vec![discovery::broadcast_target()];
    for h in &extra_hosts {
        to.extend((h.as_str(), discovery::DISCOVERY_PORT).to_socket_addrs().into_iter().flatten());
    }
    let found = discovery::discover(&to, Duration::from_millis(timeout_ms.min(30_000) as u64))
        .map_err(|e| SensBridgeError::Network { reason: e.to_string() })?;
    Ok(found
        .into_iter()
        .map(|d| FoundDevice {
            id: d.announcement.device_id.to_hex(),
            name: d.announcement.name,
            kind: d.announcement.kind.into(),
            host: d.addr.ip().to_string(),
            port: d.announcement.tcp_port,
            pairing_open: d.announcement.pairing_open,
        })
        .collect())
}

fn id(s: &str) -> Res<DeviceId> {
    s.parse().map_err(invalid)
}

#[derive(uniffi::Object)]
pub struct SensBridge {
    node: Node,
    display: Arc<Display>,
}

#[uniffi::export]
impl SensBridge {
    /// `identity` comes from [`generate_identity`]. Interrupted recordings are
    /// not touched here; see [`Self::recover_recordings`].
    #[uniffi::constructor]
    pub fn new(settings: Settings, identity: Vec<u8>, callbacks: Arc<dyn AppCallbacks>) -> Res<Arc<Self>> {
        #[cfg(target_os = "android")]
        android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("SensBridge"));
        let state = PathBuf::from(&settings.state_dir);
        std::fs::create_dir_all(&state).map_err(CoreError::from)?;
        let policy = if settings.drop_video_first { rec::StoragePolicy::DropVideoFirst } else { rec::StoragePolicy::Stop };
        let display = Display::start(callbacks.clone()).map_err(CoreError::from)?;
        let node = Node::new(
            NodeConfig {
                name: settings.device_name,
                kind: p::DeviceKind::Android,
                software_version: settings.app_version,
                identity: Identity::import_secret(&identity).map_err(CoreError::from)?,
                trust: TrustStore::open(&state.join("trust.json")).map_err(CoreError::from)?,
                recordings_dir: settings.recordings_dir.into(),
                recorder: rec::RecorderConfig { min_free_bytes: settings.keep_free_bytes, storage_policy: policy, ..Default::default() },
                storage: Arc::new(rec::DiskProbe),
                // Devices never switch on phone sensors; only the user does.
                permissions: PeerPermissions::default(),
                clock: p::ClockDomain::AndroidElapsedRealtime,
                tuning: Tuning::default(),
            },
            Arc::new(Handler { app: callbacks, display: display.clone() }),
        )?;
        // Devices do not connect to the phone, but video needs a UDP socket.
        node.listen(SocketAddr::from(([0, 0, 0, 0], 0)))?;
        Ok(Arc::new(Self { node, display }))
    }

    pub fn device_id(&self) -> String {
        self.node.device_id().to_hex()
    }
    pub fn own_details(&self) -> DeviceDetails {
        DeviceDetails::new(self.node.device_info(), None)
    }
    /// Received readings that were not shown because the app was too slow.
    pub fn display_skipped(&self) -> u64 {
        self.display.skipped.load(Relaxed)
    }
    /// Disconnect everything and finish a running recording. Blocking.
    pub fn shutdown(&self) {
        self.node.shutdown()
    }

    // ---- devices ----

    /// Pair over Wi-Fi with the code shown on the device. Blocking.
    pub fn pair_wifi(&self, endpoint: Endpoint, code: String) -> Res<String> {
        let code = PairingCode::parse(&code).map_err(CoreError::from)?;
        let link = Tcp(endpoint).connect().map_err(CoreError::from)?;
        Ok(self.node.pair(link, code)?.to_hex())
    }
    /// Pair over a Bluetooth link. Blocking.
    pub fn pair_bluetooth(&self, opener: Arc<dyn LinkOpener>, code: String) -> Res<String> {
        let code = PairingCode::parse(&code).map_err(CoreError::from)?;
        let link = Opener(opener).connect().map_err(CoreError::from)?;
        Ok(self.node.pair(link, code)?.to_hex())
    }
    pub fn paired_devices(&self) -> Vec<PairedDevice> {
        let one = |t: TrustedPeer| PairedDevice { id: t.device_id.to_hex(), name: t.name, paired_at_unix: t.paired_at_unix };
        self.node.trusted().into_iter().map(one).collect()
    }
    pub fn rename_device(&self, device: String, name: String) -> Res<()> {
        Ok(self.node.rename(id(&device)?, &name)?)
    }
    pub fn unpair(&self, device: String) -> Res<()> {
        Ok(self.node.unpair(id(&device)?)?)
    }
    /// Keep the device connected, trying Wi-Fi first, then `bluetooth` in order.
    pub fn connect(&self, device: String, wifi: Vec<Endpoint>, bluetooth: Vec<Arc<dyn LinkOpener>>) -> Res<()> {
        let mut v: Vec<Arc<dyn LinkProvider>> = vec![];
        v.extend(wifi.into_iter().map(|e| Arc::new(Tcp(e)) as _));
        v.extend(bluetooth.into_iter().map(|o| Arc::new(Opener(o)) as _));
        if v.is_empty() {
            return Err(invalid("no way to reach the device"));
        }
        Ok(self.node.connect(id(&device)?, v)?)
    }
    pub fn disconnect(&self, device: String) -> Res<()> {
        self.node.disconnect(id(&device)?);
        Ok(())
    }
    pub fn peers(&self) -> Vec<PeerInfo> {
        self.node.peers().into_iter().map(Into::into).collect()
    }
    pub fn device_details(&self, device: String) -> Res<Option<DeviceDetails>> {
        Ok(self.node.remote_device(id(&device)?).map(|d| DeviceDetails::new(d.info, d.health)))
    }
    pub fn set_telemetry_qos(&self, qos: Qos) {
        self.node.set_telemetry_qos(qos.into())
    }

    // ---- phone sensors and camera ----

    pub fn put_sensor(&self, sensor: SensorInfo) -> Res<()> {
        Ok(self.node.upsert_sensor(sensor.into())?)
    }
    pub fn set_sensor_state(&self, sensor: u32, state: SensorState, error: Option<String>) -> Res<()> {
        Ok(self.node.set_sensor_status(SensorId(sensor), state.into(), error)?)
    }
    /// Run a phone sensor for display or recording, independent of streaming.
    pub fn enable_sensor(&self, sensor: u32, rate_hz: Option<f64>) -> Res<Option<f64>> {
        Ok(self.node.enable_sensor(SensorId(sensor), rate_hz)?)
    }
    /// `timestamp_ns` is `SensorEvent.timestamp`, unchanged.
    pub fn publish_f32(&self, sensor: u32, timestamp_ns: u64, accuracy: i8, values: Vec<f32>) -> Res<()> {
        Ok(self.node.publish(SensorId(sensor), timestamp_ns, accuracy, SampleValues::F32(values))?)
    }
    pub fn publish_f64(&self, sensor: u32, timestamp_ns: u64, accuracy: i8, values: Vec<f64>) -> Res<()> {
        Ok(self.node.publish(SensorId(sensor), timestamp_ns, accuracy, SampleValues::F64(values))?)
    }
    /// Sound of a microphone: 16-bit little-endian, channels interleaved.
    /// `timestamp_ns` belongs to the first frame, `first_frame` is its position
    /// since the microphone started; 0 begins a new take. Skip positions for
    /// sound that was lost, so that the gap stays visible.
    pub fn publish_sound(&self, sensor: u32, timestamp_ns: u64, first_frame: u64, rate_hz: u32, channels: u8, pcm: Vec<u8>) -> Res<()> {
        let (values, odd) = pcm.as_chunks::<2>();
        if !odd.is_empty() {
            return Err(invalid("sound has an odd number of bytes"));
        }
        let values = values.iter().map(|b| i16::from_le_bytes(*b)).collect();
        Ok(self.node.publish_sound(SensorId(sensor), timestamp_ns, first_frame, rate_hz, channels, values)?)
    }
    /// For what was unplugged. A sensor that is only off stays listed.
    pub fn remove_sensor(&self, sensor: u32) -> Res<()> {
        Ok(self.node.remove_sensor(SensorId(sensor))?)
    }
    pub fn put_camera(&self, camera: CameraInfo) -> Res<()> {
        Ok(self.node.upsert_camera(camera.into())?)
    }
    pub fn remove_camera(&self, camera: u32) -> Res<()> {
        Ok(self.node.remove_camera(camera)?)
    }
    /// SPS and PPS in Annex B form, whenever the encoder reports them.
    pub fn publish_codec_config(&self, camera: u32, rotation: u16, config: Vec<u8>) -> Res<()> {
        Ok(self.node.publish_codec_config(camera, rotation, &config)?)
    }
    pub fn publish_frame(&self, camera: u32, timestamp_ns: u64, keyframe: bool, rotation: u16, data: Vec<u8>) -> Res<()> {
        Ok(self.node.publish_frame(camera, timestamp_ns, keyframe, rotation, &data)?)
    }

    // ---- streaming ----

    /// Send a phone sensor to a device, or stop doing so. The setting is kept
    /// across reconnects.
    pub fn send_sensor(&self, device: String, sensor: u32, rate_hz: Option<f64>, on: bool) -> Res<()> {
        Ok(self.node.push_stream(id(&device)?, StreamId::for_sensor(SensorId(sensor)), rate_hz, on)?)
    }
    pub fn send_camera(&self, device: String, camera: u32, on: bool) -> Res<()> {
        Ok(self.node.push_stream(id(&device)?, StreamId::for_camera(camera), None, on)?)
    }
    /// Receive a sensor of a device. Returns the request id used in
    /// `AppEvent.RequestFailed`.
    pub fn subscribe_sensor(&self, device: String, sensor: u32, rate_hz: f64) -> Res<u32> {
        Ok(self.node.subscribe(id(&device)?, StreamSpec::Sensor { sensor_id: SensorId(sensor), rate_hz })?)
    }
    pub fn subscribe_camera(&self, device: String, camera: CameraInfo) -> Res<u32> {
        let c: p::CameraDescriptor = camera.into();
        Ok(self.node.subscribe(id(&device)?, StreamSpec::Video { camera_id: c.camera_id, params: c.params })?)
    }
    pub fn unsubscribe(&self, device: String, stream: u32) -> Res<u32> {
        Ok(self.node.unsubscribe(id(&device)?, StreamId(stream))?)
    }
    /// Set the rate of a device's sensor independent of subscriptions.
    pub fn configure_device_sensor(&self, device: String, sensor: u32, rate_hz: Option<f64>) -> Res<u32> {
        Ok(self.node.configure_remote_sensor(id(&device)?, SensorId(sensor), rate_hz)?)
    }
    pub fn request_keyframe(&self, device: String, camera: u32) -> Res<()> {
        Ok(self.node.request_remote_keyframe(id(&device)?, StreamId::for_camera(camera))?)
    }

    // ---- recording ----

    /// Start recording on the phone. Does not start or stop any stream.
    /// `devices` and `streams` name what to record with mode `SELECTED` and
    /// otherwise narrow the mode down.
    pub fn start_recording(&self, mode: RecordMode, devices: Vec<String>, streams: Vec<StreamRef>) -> Res<String> {
        let s = rec::Selection {
            mode: mode.into(),
            devices: devices.iter().map(|d| id(d)).collect::<Res<_>>()?,
            streams: streams.iter().map(key).collect::<Res<_>>()?,
        };
        if s.mode == rec::Mode::Selected && s.devices.is_empty() && s.streams.is_empty() {
            return Err(invalid("nothing is selected"));
        }
        Ok(self.node.start_recording(s)?)
    }
    pub fn stop_recording(&self) -> Res<String> {
        Ok(self.node.stop_recording()?)
    }
    /// Finish the current session and begin a new one with the same selection.
    pub fn restart_recording(&self) -> Res<String> {
        Ok(self.node.restart_recording()?)
    }
    /// Wait until all stopped recordings are safely on disk. Blocking.
    pub fn wait_recording_finished(&self, timeout_ms: u32) -> bool {
        self.node.recorder().wait_finalized(Duration::from_millis(timeout_ms as u64))
    }
    pub fn recording_status(&self) -> RecordingStatus {
        self.node.recorder().status().into()
    }
    /// Record on the device's own storage. An empty list means every sensor.
    pub fn start_device_recording(&self, device: String, streams: Vec<u32>) -> Res<u32> {
        let c = p::RecordingCommand::Start { streams: streams.into_iter().map(StreamId).collect() };
        Ok(self.node.control_remote_recording(id(&device)?, c)?)
    }
    pub fn stop_device_recording(&self, device: String) -> Res<u32> {
        Ok(self.node.control_remote_recording(id(&device)?, p::RecordingCommand::Stop)?)
    }

    // ---- finished recordings (all blocking) ----

    /// Repair recordings interrupted by a crash. Returns their names.
    pub fn recover_recordings(&self) -> Res<Vec<String>> {
        let r = self.node.recorder();
        Ok(rec::recover_sessions(r.root(), r.active_session().as_deref())?)
    }
    pub fn recordings(&self) -> Res<Vec<SavedSession>> {
        let root = self.node.recorder().root();
        Ok(rec::list_sessions(root)?.into_iter().map(|s| SavedSession::new(s, root)).collect())
    }
    pub fn verify_recording(&self, session: String) -> Res<VerifyResult> {
        let v = rec::verify_session(self.node.recorder().root(), &session)?;
        Ok(VerifyResult {
            intact: v.is_intact(),
            files_checked: v.files_checked,
            records_checked: v.records_checked,
            problems: v.problems.iter().map(|p| format!("{}: {}", p.path, p.problem)).collect(),
        })
    }
    pub fn delete_recording(&self, session: String) -> Res<()> {
        let r = self.node.recorder();
        Ok(rec::delete_session(r.root(), &session, r.active_session().as_deref())?)
    }
    /// One CSV file per sensor. Returns the paths.
    pub fn export_csv(&self, session: String, out_dir: String) -> Res<Vec<String>> {
        let v = rec::export_csv(self.node.recorder().root(), &session, &PathBuf::from(out_dir))?;
        Ok(v.iter().map(|p| p.to_string_lossy().into_owned()).collect())
    }
    /// One WAV file per start of a microphone, of one stream or of all.
    pub fn export_wav(&self, session: String, stream: Option<StreamRef>, out_dir: String) -> Res<Vec<WavFile>> {
        let only = stream.as_ref().map(key).transpose()?;
        let v = rec::export_wav(self.node.recorder().root(), &session, only, &PathBuf::from(out_dir))?;
        let one = |f: &rec::WavFile| WavFile { path: f.path.to_string_lossy().into_owned(), key: f.stream.into(), filled_frames: f.filled_frames, frames: f.frames, rate_hz: f.rate_hz };
        Ok(v.iter().map(one).collect())
    }
    /// About `max_points` samples of a recorded sensor, for a chart. For a
    /// microphone: its level per channel in dB relative to full scale.
    pub fn load_series(&self, session: String, stream: StreamRef, max_points: u32) -> Res<SampleBlock> {
        let v = rec::load_series(self.node.recorder().root(), &session, key(&stream)?, max_points.clamp(1, 100_000) as usize)?;
        Ok(SampleBlock::new(&v))
    }
}

fn key(s: &StreamRef) -> Res<rec::StreamKey> {
    Ok(rec::StreamKey { device_id: id(&s.device)?, stream_id: StreamId(s.stream) })
}
