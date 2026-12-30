//! Node state and message routing.

use crate::connect::{self, PairingWindow, Supervisor};
use crate::session::{Rates, RxStream, Session};
use crate::{lock, now_ns, udp, unix_seconds, ConnectionState, CoreError, Event, IncomingFrame, IncomingSound, NodeConfig, NodeHandler};
use crate::{PeerPermissions, TelemetryQos, TransportKind, Tuning};
use sb_clock::{ClockEstimate, ClockEstimator};
use sb_crypto::{Identity, PairingCode, SessionCrypto, TrustStore, TrustedPeer};
use sb_protocol::*;
use sb_recorder::{fmp4, manifest::ClockRecord, Mode, Origin, Recorder, RecorderConfig, RecorderState, Selection, StreamInfo, StreamKey, StreamMedia};
use sb_registry::{DeviceRegistry, LocalCapabilities, RemoteDevice};
use sb_transport::{discovery, Link, LinkProvider};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

const PAIRING_ATTEMPTS: u32 = 5;

/// Why a local sensor should run. The sensor runs at the highest rate asked
/// for; every consumer sees that same stream and its true rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Demand {
    Local,
    Push(DeviceId),
    Subscriber(DeviceId),
    RemoteConfig(DeviceId),
}

struct Publisher {
    info: StreamInfo,
    shape: Option<(DataType, usize)>,
    next_seq: u64,
    frame_index: u64,
    /// Sound: number of the current take, its rate and its next frame.
    take: (u32, u32, u64),
    sessions: Vec<Arc<Session>>,
    /// Latest SPS/PPS, repeated in front of every keyframe.
    codec_config: Vec<u8>,
}

#[derive(Default)]
struct Peer {
    session: Option<Arc<Session>>,
    state: ConnectionState,
    detail: Option<String>,
    supervisor: Option<Arc<Supervisor>>,
    lost_at: Option<Instant>,
    instance: u64,
    /// Survive reconnects, so duplicates and gaps across them are seen.
    trackers: HashMap<StreamId, SequenceTracker>,
    /// Streams this node wants from the peer.
    wants: BTreeMap<StreamId, StreamSpec>,
    /// Local streams this node pushes to the peer.
    pushes: BTreeSet<StreamId>,
    recording: Option<RemoteRecordingStatus>,
    /// Secondary clocks of the peer (its MCU): offset and uncertainty.
    clocks: BTreeMap<ClockDomain, (i64, u64)>,
}

pub(crate) struct Inner {
    pub identity: Identity,
    pub device_id: DeviceId,
    pub trust: Mutex<TrustStore>,
    pub tuning: Tuning,
    pub pairing: Mutex<Option<PairingWindow>>,
    qos: Mutex<TelemetryQos>,
    permissions: PeerPermissions,
    recorder_config: Mutex<RecorderConfig>,
    recorder: Recorder,
    handler: Arc<dyn NodeHandler>,
    caps: Mutex<LocalCapabilities>,
    registry: Mutex<DeviceRegistry>,
    peers: Mutex<HashMap<DeviceId, Peer>>,
    index: RwLock<HashMap<u32, Arc<Session>>>,
    publishers: RwLock<HashMap<StreamId, Arc<Mutex<Publisher>>>>,
    demands: Mutex<BTreeMap<SensorId, BTreeMap<Demand, f64>>>,
    udp: RwLock<Option<Arc<UdpSocket>>>,
    listen_port: Mutex<Option<u16>>,
    next_request: AtomicU32,
    stop: Arc<AtomicBool>,
    clock: ClockDomain,
    /// Secondary clocks of this device.
    clocks: Mutex<BTreeMap<ClockDomain, (i64, u64)>>,
}

/// Statistics of one stream over the current session.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamStats {
    pub stream: StreamId,
    pub received: u64,
    pub missing: u64,
    pub duplicates: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PeerStatus {
    pub device: DeviceId,
    pub name: String,
    pub state: ConnectionState,
    pub detail: Option<String>,
    pub transport: Option<TransportKind>,
    pub address: Option<String>,
    pub connected_for: Option<Duration>,
    pub rtt_ns: Option<u64>,
    pub clock: Option<ClockEstimate>,
    pub tx_bps: u64,
    pub rx_bps: u64,
    pub loss_permille: u32,
    /// Acquisition-to-arrival latency and its uncertainty.
    pub latency_ns: Option<(u64, u64)>,
    pub queue_fill_permille: u32,
    pub send_dropped: u64,
    pub rejected_datagrams: u64,
    pub tx_datagrams: u64,
    pub rx_datagrams: u64,
    pub datagram_path: bool,
    pub incoming: Vec<StreamStats>,
    pub outgoing: Vec<StreamId>,
    pub recording: Option<RemoteRecordingStatus>,
}

/// Handle to a running node. Dropping it shuts everything down.
pub struct Node(Arc<Inner>);

impl Drop for Node {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Node {
    pub fn new(cfg: NodeConfig, handler: Arc<dyn NodeHandler>) -> Result<Self, CoreError> {
        let device_id = cfg.identity.device_id();
        let mut r = [0u8; 8];
        getrandom::fill(&mut r).map_err(|_| CoreError::Invalid("no randomness"))?;
        let caps = LocalCapabilities::new(DeviceInfo {
            device_id,
            name: cfg.name,
            kind: cfg.kind,
            software_version: cfg.software_version,
            instance_id: u64::from_le_bytes(r),
            capability_version: 1,
            supports_local_recording: cfg.permissions.control_recording,
            sensors: vec![],
            cameras: vec![],
        })?;
        let peers = cfg.trust.iter().map(|p| (p.device_id, Peer::default())).collect();
        let inner = Arc::new(Inner {
            recorder: Recorder::new(cfg.recordings_dir, device_id, cfg.storage, Arc::new(now_ns)),
            identity: cfg.identity,
            device_id,
            trust: Mutex::new(cfg.trust),
            qos: Mutex::new(cfg.tuning.telemetry_qos),
            tuning: cfg.tuning,
            pairing: Mutex::new(None),
            permissions: cfg.permissions,
            recorder_config: Mutex::new(cfg.recorder),
            handler,
            caps: Mutex::new(caps),
            registry: Mutex::default(),
            peers: Mutex::new(peers),
            index: RwLock::default(),
            publishers: RwLock::default(),
            demands: Mutex::default(),
            udp: RwLock::new(None),
            listen_port: Mutex::new(None),
            next_request: AtomicU32::new(1),
            stop: Arc::new(AtomicBool::new(false)),
            clock: cfg.clock,
            clocks: Mutex::default(),
        });
        let i = inner.clone();
        std::thread::Builder::new().name("sb-house".into()).spawn(move || i.housekeeping())?;
        Ok(Self(inner))
    }

    pub fn device_id(&self) -> DeviceId {
        self.0.device_id
    }
    pub fn device_info(&self) -> DeviceInfo {
        lock(&self.0.caps).snapshot().clone()
    }
    pub fn recorder(&self) -> &Recorder {
        &self.0.recorder
    }
    pub fn set_recorder_config(&self, c: RecorderConfig) {
        *lock(&self.0.recorder_config) = c;
    }
    pub fn start_recording(&self, s: Selection) -> Result<String, CoreError> {
        Ok(self.0.start_recording(s)?)
    }
    /// Stop recording. Finalizing continues in the background.
    pub fn stop_recording(&self) -> Result<String, CoreError> {
        self.0.recorder.set_clocks(self.0.clock_records());
        Ok(self.0.recorder.stop()?)
    }
    pub fn restart_recording(&self) -> Result<String, CoreError> {
        Ok(self.0.restart_recording()?)
    }
    pub fn set_telemetry_qos(&self, q: TelemetryQos) {
        *lock(&self.0.qos) = q;
    }

    // ---- connectivity --------------------------------------------------------

    /// Accept TCP connections, and UDP on the same port. Returns the address.
    pub fn listen(&self, addr: SocketAddr) -> Result<SocketAddr, CoreError> {
        let l = TcpListener::bind(addr)?;
        let local = l.local_addr()?;
        self.0.start_udp(local)?;
        *lock(&self.0.listen_port) = Some(local.port());
        let i = self.0.clone();
        std::thread::Builder::new().name("sb-listen".into()).spawn(move || connect::listen(i, l))?;
        Ok(local)
    }

    /// Answer discovery queries on `addr` (normally port 47800).
    pub fn serve_discovery(&self, addr: SocketAddr) -> Result<SocketAddr, CoreError> {
        let s = UdpSocket::bind(addr)?;
        let local = s.local_addr()?;
        let i = self.0.clone();
        std::thread::Builder::new().name("sb-discovery".into()).spawn(move || {
            let describe = || {
                let (name, kind) = {
                    let c = lock(&i.caps);
                    (c.snapshot().name.clone(), c.snapshot().kind)
                };
                discovery::Announcement {
                    device_id: i.device_id,
                    name,
                    kind,
                    tcp_port: lock(&i.listen_port).unwrap_or(0),
                    pairing_open: i.pairing_code().is_some(),
                }
            };
            if let Err(e) = discovery::serve(&s, &i.stop, describe) {
                log::warn!("discovery stopped: {e}");
            }
        })?;
        Ok(local)
    }

    /// Serve a link accepted by platform code (RFCOMM, BLE). Blocks until it ends.
    pub fn accept_link(&self, link: Link) -> Result<(), CoreError> {
        connect::accept(&self.0, link, || ())
    }

    /// Allow one device to pair within `ttl`. Show the code to the user only.
    pub fn open_pairing(&self, ttl: Duration) -> Result<PairingCode, CoreError> {
        let code = PairingCode::generate()?;
        *lock(&self.0.pairing) =
            Some(PairingWindow { code: code.clone(), expires: Instant::now() + ttl, attempts_left: PAIRING_ATTEMPTS });
        Ok(code)
    }
    pub fn close_pairing(&self) {
        *lock(&self.0.pairing) = None;
    }

    /// Pair with the device behind `link` using the code it displays.
    pub fn pair(&self, link: Link, code: PairingCode) -> Result<DeviceId, CoreError> {
        connect::pair(&self.0, link, code)
    }

    pub fn trusted(&self) -> Vec<TrustedPeer> {
        lock(&self.0.trust).iter().cloned().collect()
    }
    pub fn rename(&self, device: DeviceId, name: &str) -> Result<(), CoreError> {
        if name.trim().is_empty() || name.len() > model::MAX_NAME {
            return Err(CoreError::Invalid("device name"));
        }
        if !lock(&self.0.trust).rename(&device, name.trim())? {
            return Err(CoreError::NotPaired(device));
        }
        self.0.emit(Event::DeviceChanged(device));
        Ok(())
    }
    pub fn unpair(&self, device: DeviceId) -> Result<(), CoreError> {
        self.0.disconnect(device, ByeReason::Unpaired);
        let known = lock(&self.0.trust).remove(&device)?;
        lock(&self.0.peers).remove(&device);
        lock(&self.0.registry).remove(&device);
        self.0.release_peer_demands(device, |_| true);
        self.0.emit(Event::DeviceChanged(device));
        known.then_some(()).ok_or(CoreError::NotPaired(device))
    }

    /// Keep `device` connected in the background, preferring providers in the
    /// given order. Progress is reported through [`Event::Connection`].
    pub fn connect(&self, device: DeviceId, providers: Vec<Arc<dyn LinkProvider>>) -> Result<(), CoreError> {
        if self.0.stopping() {
            return Err(CoreError::ShuttingDown);
        }
        if lock(&self.0.trust).get(&device).is_none() {
            return Err(CoreError::NotPaired(device));
        }
        // Outgoing sessions need a local datagram socket as well.
        self.0.start_udp(SocketAddr::from(([0, 0, 0, 0], 0)))?;
        let old = lock(&self.0.peers).entry(device).or_default().supervisor.take();
        old.iter().for_each(|s| s.replace());
        let sup = connect::supervise(self.0.clone(), device, providers)?;
        lock(&self.0.peers).entry(device).or_default().supervisor = Some(sup);
        Ok(())
    }
    /// Also ends what was sent to the device: a microphone must not stay on for
    /// a device that the user has disconnected.
    pub fn disconnect(&self, device: DeviceId) {
        self.0.disconnect(device, ByeReason::UserRequest);
        if let Some(p) = lock(&self.0.peers).get_mut(&device) {
            p.pushes.clear();
        }
        self.0.release_peer_demands(device, |d| matches!(d, Demand::Push(_)));
    }

    // ---- local capabilities and data ------------------------------------------

    pub fn upsert_sensor(&self, d: SensorDescriptor) -> Result<(), CoreError> {
        let i = &self.0;
        let msg = lock(&i.caps).upsert_sensor(d.clone())?;
        let stream = StreamId::for_sensor(d.sensor_id);
        let info = i.local_info(stream, StreamMedia::Sensor(Box::new(d.clone())), d.clock, d.simulated);
        i.recorder.describe(info.clone());
        let shape = Some((d.data_type, d.channels.len()));
        i.upsert_publisher(stream, info, shape);
        i.broadcast(&msg);
        Ok(())
    }

    pub fn remove_sensor(&self, id: SensorId) -> Result<(), CoreError> {
        let msg = lock(&self.0.caps).remove_sensor(id)?;
        self.0.drop_publisher(StreamId::for_sensor(id), CloseReason::SensorGone);
        if lock(&self.0.demands).remove(&id).is_some() {
            let _ = self.0.handler.set_sensor_demand(id, None);
        }
        self.0.broadcast(&msg);
        Ok(())
    }

    /// Report a hardware state change (fault, unplugged, back again).
    pub fn set_sensor_status(&self, id: SensorId, a: Availability, error: Option<String>) -> Result<(), CoreError> {
        if let Some(m) = lock(&self.0.caps).set_status(id, a, error)? {
            self.0.broadcast(&m);
        }
        Ok(())
    }

    /// Run a sensor for local use, independent of streaming and recording.
    pub fn enable_sensor(&self, id: SensorId, rate_hz: Option<f64>) -> Result<Option<f64>, CoreError> {
        self.0.demand(id, Demand::Local, rate_hz)
    }

    /// Publish one reading. `timestamp_ns` is the acquisition time in the
    /// sensor's declared clock domain and is never altered.
    pub fn publish(&self, id: SensorId, timestamp_ns: u64, accuracy: i8, values: SampleValues) -> Result<(), CoreError> {
        let stream = StreamId::for_sensor(id);
        let p = self.0.publisher(stream).ok_or(sb_registry::RegistryError::UnknownSensor(id))?;
        let mut p = lock(&p);
        if p.shape != Some((values.data_type(), values.len())) {
            return Err(CoreError::Invalid("sample does not match the sensor description"));
        }
        let s = Sample { sequence: p.next_seq, timestamp_ns, accuracy, values };
        p.next_seq += 1;
        // The split: recorder and network each get their own copy.
        self.0.recorder.offer_sample(p.info.key, &s);
        p.sessions.iter().for_each(|x| x.push_sample(stream, &s));
        Ok(())
    }

    /// Publish sound of a microphone, channels interleaved. `timestamp_ns` is
    /// the acquisition time of the first frame, `first_frame` its position since
    /// the microphone started; 0 begins a new take. Skip positions for sound
    /// that was lost, so that the gap stays visible.
    pub fn publish_sound(&self, id: SensorId, timestamp_ns: u64, first_frame: u64, rate_hz: u32, channels: u8, pcm: Vec<i16>) -> Result<(), CoreError> {
        let stream = StreamId::for_sensor(id);
        let p = self.0.publisher(stream).ok_or(sb_registry::RegistryError::UnknownSensor(id))?;
        let mut p = lock(&p);
        if p.shape != Some((DataType::I16, channels as usize)) {
            return Err(CoreError::Invalid("not a microphone with this number of channels"));
        }
        let (take, rate, next) = p.take;
        let new = first_frame == 0;
        if !new && (rate != rate_hz || first_frame < next) {
            return Err(CoreError::Invalid("sound does not continue the current take"));
        }
        let b = SoundBlock { rate_hz, channels, take: if new { take.wrapping_add(1) } else { take }, first_frame, pcm };
        b.validate()?;
        p.take = (b.take, rate_hz, first_frame + b.frames() as u64);
        let seq = p.next_seq;
        p.next_seq += 1;
        let payload = Arc::new(b.encode());
        self.0.recorder.offer_sound(p.info.key, seq, timestamp_ns, &payload);
        p.sessions.iter().for_each(|s| s.push_sound(stream, seq, timestamp_ns, &payload));
        Ok(())
    }

    pub fn upsert_camera(&self, c: CameraDescriptor) -> Result<(), CoreError> {
        let i = &self.0;
        let stream = StreamId::for_camera(c.camera_id);
        let info = i.local_info(stream, StreamMedia::Video(c.params), c.clock, c.simulated);
        let msg = lock(&i.caps).upsert_camera(c)?;
        i.recorder.describe(info.clone());
        i.upsert_publisher(stream, info, None);
        i.broadcast(&msg);
        Ok(())
    }
    pub fn remove_camera(&self, id: u32) -> Result<(), CoreError> {
        let msg = lock(&self.0.caps).remove_camera(id)?;
        self.0.drop_publisher(StreamId::for_camera(id), CloseReason::Requested);
        self.0.broadcast(&msg);
        Ok(())
    }

    /// New SPS/PPS (Annex B) from the encoder.
    pub fn publish_codec_config(&self, camera: u32, rotation: u16, config: &[u8]) -> Result<(), CoreError> {
        let stream = StreamId::for_camera(camera);
        let p = self.0.publisher(stream).ok_or(sb_registry::RegistryError::UnknownCamera(camera))?;
        let mut p = lock(&p);
        p.codec_config = config.to_vec();
        if let StreamMedia::Video(params) = p.info.media {
            self.0.recorder.offer_video_config(p.info.key, params, rotation, config);
        }
        Ok(())
    }

    /// Publish one encoded access unit.
    pub fn publish_frame(&self, camera: u32, timestamp_ns: u64, keyframe: bool, rotation: u16, data: &[u8]) -> Result<(), CoreError> {
        let stream = StreamId::for_camera(camera);
        let p = self.0.publisher(stream).ok_or(sb_registry::RegistryError::UnknownCamera(camera))?;
        let mut need_key = false;
        {
            let mut p = lock(&p);
            let StreamMedia::Video(params) = p.info.media else { return Err(CoreError::Invalid("not a camera")) };
            let seq = p.next_seq;
            p.next_seq += 1;
            self.0.recorder.offer_frame(p.info.key, seq, timestamp_ns, keyframe, data);
            if p.sessions.is_empty() {
                return Ok(());
            }
            let mut unit = Vec::with_capacity(data.len() + p.codec_config.len());
            if keyframe {
                // Self-contained keyframes: a receiver can join or recover here.
                unit.extend_from_slice(&p.codec_config);
            }
            unit.extend_from_slice(data);
            let f = VideoFrame { codec: params.codec, rotation_deg: rotation, frame_index: p.frame_index, data: unit };
            p.frame_index += 1;
            let payload = Arc::new(f.encode());
            let mut hf = if keyframe { flags::KEYFRAME } else { 0 };
            if p.info.simulated {
                hf |= flags::SIMULATED;
            }
            for s in &p.sessions {
                need_key |= s.push_video(stream, seq, timestamp_ns, hf, &payload);
            }
        }
        if need_key {
            self.0.emit(Event::KeyframeNeeded { camera_id: camera });
        }
        Ok(())
    }

    // ---- streaming -------------------------------------------------------------

    /// Start or stop sending a local stream to `device`. Kept across reconnects.
    pub fn push_stream(&self, device: DeviceId, stream: StreamId, rate_hz: Option<f64>, on: bool) -> Result<(), CoreError> {
        let i = &self.0;
        if lock(&i.trust).get(&device).is_none() {
            return Err(CoreError::NotPaired(device));
        }
        if i.publisher(stream).is_none() {
            return Err(CoreError::Invalid("unknown local stream"));
        }
        if let Some(sensor) = stream.sensor() {
            let rate = if on { Some(rate_hz.unwrap_or(1.0)) } else { None };
            i.demand(sensor, Demand::Push(device), rate)?;
        }
        let session = {
            let mut p = lock(&i.peers);
            let p = p.entry(device).or_default();
            if on {
                p.pushes.insert(stream);
            } else {
                p.pushes.remove(&stream);
            }
            p.session.clone()
        };
        if let Some(s) = session {
            if on {
                if let Err(e) = i.open_outgoing(&s, stream) {
                    // Refused: above all a microphone must not keep running.
                    lock(&i.peers).entry(device).or_default().pushes.remove(&stream);
                    if let Some(sensor) = stream.sensor() {
                        i.demand(sensor, Demand::Push(device), None)?;
                    }
                    return Err(e);
                }
            } else {
                i.close_outgoing(&s, stream, CloseReason::Requested);
            }
        }
        Ok(())
    }

    /// Request a remote stream. Kept across reconnects until unsubscribed.
    pub fn subscribe(&self, device: DeviceId, spec: StreamSpec) -> Result<u32, CoreError> {
        let stream = spec_stream(&spec);
        let request_id = self.0.next_request.fetch_add(1, Relaxed);
        let s = {
            let mut p = lock(&self.0.peers);
            let p = p.get_mut(&device).ok_or(CoreError::NotPaired(device))?;
            p.wants.insert(stream, spec.clone());
            p.session.clone()
        };
        if let Some(s) = s {
            s.send_control(Control::Subscribe { request_id, spec });
        }
        Ok(request_id)
    }
    pub fn unsubscribe(&self, device: DeviceId, stream: StreamId) -> Result<u32, CoreError> {
        let request_id = self.0.next_request.fetch_add(1, Relaxed);
        let s = {
            let mut p = lock(&self.0.peers);
            let p = p.get_mut(&device).ok_or(CoreError::NotPaired(device))?;
            p.wants.remove(&stream);
            p.session.clone()
        };
        if let Some(s) = s {
            s.send_control(Control::Unsubscribe { request_id, stream_id: stream });
        }
        Ok(request_id)
    }

    pub fn configure_remote_sensor(&self, device: DeviceId, sensor_id: SensorId, rate_hz: Option<f64>) -> Result<u32, CoreError> {
        self.0.request(device, |request_id| Control::ConfigureSensor {
            request_id,
            sensor_id,
            enabled: rate_hz.is_some(),
            rate_hz,
        })
    }
    pub fn control_remote_recording(&self, device: DeviceId, command: RecordingCommand) -> Result<u32, CoreError> {
        self.0.request(device, |request_id| Control::Recording { request_id, command })
    }
    pub fn request_remote_keyframe(&self, device: DeviceId, stream: StreamId) -> Result<(), CoreError> {
        self.0.session(device)?.request_keyframe(stream);
        Ok(())
    }
    pub fn publish_health(&self, h: HealthReport) {
        self.0.broadcast(&Control::Health(h));
    }
    /// Relation of a secondary local clock (MCU) to this device's clock:
    /// `domain_time + offset_ns = device_time`. Repeat it about every second.
    pub fn publish_clock_relation(&self, domain: ClockDomain, offset_ns: i64, uncertainty_ns: u64) {
        lock(&self.0.clocks).insert(domain, (offset_ns, uncertainty_ns));
        self.0.broadcast(&Control::ClockRelation { domain, offset_ns, uncertainty_ns });
    }

    // ---- status ----------------------------------------------------------------

    pub fn remote_device(&self, device: DeviceId) -> Option<RemoteDevice> {
        lock(&self.0.registry).get(&device).cloned()
    }

    pub fn peers(&self) -> Vec<PeerStatus> {
        let names: HashMap<_, _> = lock(&self.0.trust).iter().map(|p| (p.device_id, p.name.clone())).collect();
        let peers = lock(&self.0.peers);
        let mut v: Vec<_> = peers
            .iter()
            .map(|(id, p)| {
                let s = p.session.as_ref();
                let rates: Rates = s.map(|s| *lock(&s.rates)).unwrap_or_default();
                let q = s.map(|s| s.queue_stats()).unwrap_or_default();
                let clock = s.map(|s| lock(&s.clock).clone()).and_then(|c| c);
                let count = |f: fn(&crate::session::Counters) -> &std::sync::atomic::AtomicU64| {
                    s.map_or(0, |s| f(&s.counters).load(Relaxed))
                };
                PeerStatus {
                    device: *id,
                    name: names.get(id).cloned().unwrap_or_default(),
                    state: p.state,
                    detail: p.detail.clone(),
                    transport: s.map(|s| s.kind),
                    address: s.map(|s| s.link_peer.clone()),
                    connected_for: s.map(|s| s.started.elapsed()),
                    rtt_ns: clock.as_ref().and_then(ClockEstimator::last_rtt_ns),
                    clock: clock.and_then(|c| c.estimate(now_ns())),
                    tx_bps: rates.tx_bps,
                    rx_bps: rates.rx_bps,
                    loss_permille: rates.loss_permille,
                    latency_ns: rates.latency_ns,
                    queue_fill_permille: q.fill_permille,
                    send_dropped: q.sensor_dropped + q.sound_dropped + q.video_dropped,
                    rejected_datagrams: count(|c| &c.rx_rejected),
                    tx_datagrams: count(|c| &c.tx_datagrams),
                    rx_datagrams: count(|c| &c.rx_datagrams),
                    datagram_path: s.is_some_and(|s| s.datagram_up()),
                    incoming: p
                        .trackers
                        .iter()
                        .map(|(k, t)| StreamStats { stream: *k, received: t.received(), missing: t.missing(), duplicates: t.duplicates() })
                        .collect(),
                    outgoing: s.map_or(vec![], |s| self.0.outgoing_of(s)),
                    recording: p.recording.clone(),
                }
            })
            .collect();
        v.sort_by_key(|p| p.device);
        v
    }

    /// Close all sessions and finish any recording. Idempotent.
    pub fn shutdown(&self) {
        let i = &self.0;
        if i.stop.swap(true, Relaxed) {
            return;
        }
        let (sessions, sups): (Vec<_>, Vec<_>) = {
            let mut p = lock(&i.peers);
            (p.values().filter_map(|p| p.session.clone()).collect(), p.values_mut().filter_map(|p| p.supervisor.take()).collect())
        };
        sups.iter().for_each(|s: &Arc<Supervisor>| s.stop());
        sessions.iter().for_each(|s: &Arc<Session>| s.close_gracefully(ByeReason::Shutdown));
        if let Some(port) = *lock(&i.listen_port) {
            // Wake the blocking accept so it notices the stop flag.
            let _ = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(200));
        }
        let _ = i.recorder.stop();
        i.recorder.wait_finalized(Duration::from_secs(10));
    }
}

fn spec_stream(s: &StreamSpec) -> StreamId {
    match s {
        StreamSpec::Sensor { sensor_id, .. } => StreamId::for_sensor(*sensor_id),
        StreamSpec::Video { camera_id, .. } => StreamId::for_camera(*camera_id),
    }
}

impl Inner {
    pub fn stopping(&self) -> bool {
        self.stop.load(Relaxed)
    }
    pub fn emit(&self, e: Event) {
        self.handler.on_event(e);
    }
    pub fn name(&self) -> String {
        lock(&self.caps).snapshot().name.clone()
    }
    pub fn telemetry_qos(&self) -> TelemetryQos {
        *lock(&self.qos)
    }
    pub fn udp_socket(&self) -> Option<Arc<UdpSocket>> {
        self.udp.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn session_by_index(&self, i: u32) -> Option<Arc<Session>> {
        self.index.read().unwrap_or_else(|e| e.into_inner()).get(&i).cloned()
    }

    fn start_udp(self: &Arc<Self>, addr: SocketAddr) -> Result<(), CoreError> {
        let mut slot = self.udp.write().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            let s = Arc::new(UdpSocket::bind(addr)?);
            // Keyframes arrive in bursts; the kernel may grant less.
            let _ = rustix::net::sockopt::set_socket_recv_buffer_size(&s, 1 << 20);
            *slot = Some(s.clone());
            let i = self.clone();
            std::thread::Builder::new().name("sb-udp".into()).spawn(move || udp::run(i, s))?;
        }
        Ok(())
    }

    // ---- pairing and trust -----------------------------------------------------

    pub fn pairing_code(&self) -> Option<PairingCode> {
        let mut p = lock(&self.pairing);
        if p.as_ref().is_some_and(|w| w.expires <= Instant::now() || w.attempts_left == 0) {
            *p = None;
        }
        p.as_ref().map(|w| w.code.clone())
    }
    pub fn pairing_attempt_failed(&self) {
        let left = lock(&self.pairing).as_mut().map_or(0, |w| {
            w.attempts_left = w.attempts_left.saturating_sub(1);
            w.attempts_left
        });
        self.emit(Event::PairingFailed { attempts_left: left });
    }
    pub fn add_trusted(&self, key: &[u8; 32], name: &str) -> Result<(), CoreError> {
        let name = if name.trim().is_empty() { "Unnamed device" } else { name.trim() };
        let id = lock(&self.trust).add(*key, name, unix_seconds())?;
        lock(&self.peers).entry(id).or_default();
        self.emit(Event::Paired { device: id, name: name.to_owned() });
        Ok(())
    }

    // ---- session lifecycle -----------------------------------------------------

    pub fn set_state(&self, device: DeviceId, state: ConnectionState, detail: Option<String>) {
        let transport = {
            let mut p = lock(&self.peers);
            let Some(p) = p.get_mut(&device) else { return };
            if p.session.is_some() && state != ConnectionState::Connected {
                return; // a live session decides the state
            }
            if p.state == state && detail.is_none() {
                return;
            }
            p.state = state;
            p.detail.clone_from(&detail);
            p.session.as_ref().map(|s| s.kind)
        };
        lock(&self.registry).set_connection(&device, state);
        self.emit(Event::Connection { device, state, transport, detail });
    }

    pub fn install_session(&self, s: &Arc<Session>) {
        self.index.write().unwrap_or_else(|e| e.into_inner()).insert(SessionCrypto::index_of(s.id), s.clone());
        let (old, wants, pushes) = {
            let mut p = lock(&self.peers);
            let p = p.entry(s.peer).or_default();
            p.lost_at = None;
            (p.session.replace(s.clone()), p.wants.clone(), p.pushes.clone())
        };
        let mut info = lock(&self.caps).snapshot().clone();
        info.sensors.retain(|d| d.min_version() <= s.version);
        s.send_control(Control::Capabilities(info));
        if s.kind == TransportKind::Wifi {
            let port = self.udp_socket().and_then(|u| u.local_addr().ok()).map_or(0, |a| a.port());
            s.send_control(Control::DatagramOffer { port });
        }
        for spec in wants.into_values() {
            let request_id = self.next_request.fetch_add(1, Relaxed);
            s.send_control(Control::Subscribe { request_id, spec });
        }
        for stream in pushes {
            if let Err(e) = self.open_outgoing(s, stream) {
                log::warn!("cannot resume stream {stream}: {e}");
            }
        }
        if let Some(o) = old {
            o.close("superseded by a newer connection");
        }
        self.set_state(s.peer, ConnectionState::Connected, None);
    }

    pub fn session_ended(&self, s: &Arc<Session>) {
        self.index.write().unwrap_or_else(|e| e.into_inner()).remove(&SessionCrypto::index_of(s.id));
        for p in self.publishers.read().unwrap_or_else(|e| e.into_inner()).values() {
            lock(p).sessions.retain(|x| !Arc::ptr_eq(x, s));
        }
        let reason = s.end_reason();
        let state = {
            let mut p = lock(&self.peers);
            let Some(p) = p.get_mut(&s.peer) else { return };
            if !p.session.as_ref().is_some_and(|c| Arc::ptr_eq(c, s)) {
                return; // a newer session has taken over
            }
            p.session = None;
            p.lost_at = Some(Instant::now());
            if p.supervisor.is_some() { ConnectionState::Reconnecting } else { ConnectionState::Disconnected }
        };
        self.set_state(s.peer, state, reason);
    }

    fn disconnect(&self, device: DeviceId, reason: ByeReason) {
        let (sup, s) = {
            let mut p = lock(&self.peers);
            let Some(p) = p.get_mut(&device) else { return };
            (p.supervisor.take(), p.session.clone())
        };
        if let Some(s) = sup {
            s.stop();
        }
        if let Some(s) = s {
            s.close_gracefully(reason);
        }
        self.release_peer_demands(device, |d| matches!(d, Demand::Subscriber(_)));
    }

    fn session(&self, device: DeviceId) -> Result<Arc<Session>, CoreError> {
        lock(&self.peers).get(&device).and_then(|p| p.session.clone()).ok_or(CoreError::NotConnected(device))
    }

    fn request(&self, device: DeviceId, f: impl FnOnce(u32) -> Control) -> Result<u32, CoreError> {
        let s = self.session(device)?;
        let id = self.next_request.fetch_add(1, Relaxed);
        s.send_control(f(id));
        Ok(id)
    }

    fn broadcast(&self, c: &Control) {
        let min_version = if let Control::SensorUpsert { sensor, .. } = c { sensor.min_version() } else { 1 };
        let all: Vec<_> = lock(&self.peers).values().filter_map(|p| p.session.clone()).collect();
        all.iter().filter(|s| s.version >= min_version).for_each(|s| s.send_control(c.clone()));
    }

    // ---- publishers and demand ---------------------------------------------------

    fn local_info(&self, stream: StreamId, media: StreamMedia, clock: ClockDomain, simulated: bool) -> StreamInfo {
        let c = lock(&self.caps);
        let d = c.snapshot();
        StreamInfo {
            key: StreamKey { device_id: self.device_id, stream_id: stream },
            device_name: d.name.clone(),
            device_kind: d.kind,
            origin: Origin::Local,
            media,
            clock,
            simulated,
            instance_id: d.instance_id,
        }
    }

    fn publisher(&self, s: StreamId) -> Option<Arc<Mutex<Publisher>>> {
        self.publishers.read().unwrap_or_else(|e| e.into_inner()).get(&s).cloned()
    }

    fn upsert_publisher(&self, stream: StreamId, info: StreamInfo, shape: Option<(DataType, usize)>) {
        let mut all = self.publishers.write().unwrap_or_else(|e| e.into_inner());
        match all.get(&stream) {
            Some(p) => {
                let mut p = lock(p);
                p.info = info;
                p.shape = shape;
            }
            None => {
                let p = Publisher { info, shape, next_seq: 0, frame_index: 0, take: (0, 0, 0), sessions: vec![], codec_config: vec![] };
                all.insert(stream, Arc::new(Mutex::new(p)));
            }
        }
    }

    fn drop_publisher(&self, stream: StreamId, reason: CloseReason) {
        // The entry stays: sequence numbers must not restart within one process.
        let Some(p) = self.publisher(stream) else { return };
        let sessions = std::mem::take(&mut lock(&p).sessions);
        for s in sessions {
            s.close_stream(stream);
            s.send_control(Control::StreamClose { stream_id: stream, reason });
        }
        self.recorder.forget(&StreamKey { device_id: self.device_id, stream_id: stream });
    }

    fn outgoing_of(&self, s: &Arc<Session>) -> Vec<StreamId> {
        let all = self.publishers.read().unwrap_or_else(|e| e.into_inner());
        let mut v: Vec<_> = all.keys().copied().filter(|k| s.sends(*k)).collect();
        v.sort();
        v
    }

    fn open_outgoing(&self, s: &Arc<Session>, stream: StreamId) -> Result<(), CoreError> {
        let p = self.publisher(stream).ok_or(CoreError::Invalid("unknown local stream"))?;
        let (spec, clock, simulated) = {
            let caps = lock(&self.caps);
            match stream.sensor() {
                Some(id) => {
                    let d = caps.sensor(id).ok_or(sb_registry::RegistryError::UnknownSensor(id))?;
                    if d.min_version() > s.version {
                        return Err(CoreError::Invalid("the software of the other device is too old for microphones"));
                    }
                    if d.is_sound() && !s.kind.carries_sound() {
                        return Err(CoreError::Invalid("Bluetooth LE is too slow for sound"));
                    }
                    let rate_hz = d.current_rate_hz.unwrap_or(1.0);
                    (StreamSpec::Sensor { sensor_id: id, rate_hz }, d.clock, d.simulated)
                }
                None => {
                    let id = stream.0 & !CAMERA_STREAM_BASE;
                    let c = caps.camera(id).ok_or(sb_registry::RegistryError::UnknownCamera(id))?;
                    if !s.kind.carries_video() {
                        return Err(CoreError::Invalid("this transport cannot carry video"));
                    }
                    s.set_video_ceiling(c.params.bitrate_bps);
                    (StreamSpec::Video { camera_id: id, params: c.params }, c.clock, c.simulated)
                }
            }
        };
        let camera = match spec {
            StreamSpec::Video { camera_id, .. } => Some(camera_id),
            _ => None,
        };
        {
            let mut p = lock(&p);
            // Announce first; control always overtakes data in the queue.
            s.send_control(Control::StreamOpen { stream_id: stream, spec, clock, simulated });
            if !s.sends(stream) {
                s.open_stream(stream, simulated);
            }
            if !p.sessions.iter().any(|x| Arc::ptr_eq(x, s)) {
                p.sessions.push(s.clone());
            }
        }
        if let Some(camera_id) = camera {
            self.emit(Event::KeyframeNeeded { camera_id });
        }
        Ok(())
    }

    fn close_outgoing(&self, s: &Arc<Session>, stream: StreamId, reason: CloseReason) {
        if let Some(p) = self.publisher(stream) {
            lock(&p).sessions.retain(|x| !Arc::ptr_eq(x, s));
        }
        if s.sends(stream) {
            s.close_stream(stream);
            s.send_control(Control::StreamClose { stream_id: stream, reason });
        }
    }

    /// Add, change or drop one reason for a sensor to run and apply the
    /// combined demand. Returns the configured rate; `None` when stopped or
    /// when the source is event driven and has no rate.
    fn demand(&self, id: SensorId, who: Demand, rate: Option<f64>) -> Result<Option<f64>, CoreError> {
        let desc = lock(&self.caps).sensor(id).cloned().ok_or(sb_registry::RegistryError::UnknownSensor(id))?;
        if rate.is_some_and(|r| !r.is_finite() || r <= 0.0) {
            return Err(CoreError::Invalid("sampling rate"));
        }
        let mut all = lock(&self.demands);
        let d = all.entry(id).or_default();
        let max = |d: &BTreeMap<Demand, f64>| d.values().copied().reduce(f64::max);
        let before = max(d);
        let old = match rate {
            Some(r) => d.insert(who, desc.rates.clamp(r)),
            None => d.remove(&who),
        };
        let after = max(d);
        if before == after {
            return Ok(after.and(desc.current_rate_hz));
        }
        // The handler runs under the demand lock so changes stay ordered.
        match self.handler.set_sensor_demand(id, after) {
            Ok(actual) => {
                drop(all);
                let state = if after.is_some() { Availability::Active } else { Availability::Inactive };
                let running = after.and((actual > 0.0).then_some(actual));
                let msgs = {
                    let mut c = lock(&self.caps);
                    let rate = c.set_rate(id, running).ok().flatten();
                    // Do not paint over a fault reported by the driver.
                    let faulted = matches!(desc.availability, Availability::Faulted | Availability::Unsupported) && after.is_none();
                    let status = if faulted { None } else { c.set_status(id, state, None).ok().flatten() };
                    [rate, status]
                };
                msgs.iter().flatten().for_each(|m| self.broadcast(m));
                Ok(running)
            }
            Err(e) => {
                match old {
                    Some(r) => d.insert(who, r),
                    None => d.remove(&who),
                };
                Err(CoreError::Controller(e))
            }
        }
    }

    fn release_peer_demands(&self, device: DeviceId, pick: impl Fn(Demand) -> bool) {
        let mine = |d: &Demand| {
            matches!(d, Demand::Push(x) | Demand::Subscriber(x) | Demand::RemoteConfig(x) if *x == device) && pick(*d)
        };
        let gone: Vec<_> = lock(&self.demands)
            .iter()
            .flat_map(|(id, d)| d.keys().filter(|k| mine(k)).map(|k| (*id, *k)).collect::<Vec<_>>())
            .collect();
        for (id, who) in gone {
            if let Err(e) = self.demand(id, who, None) {
                log::warn!("sensor {id} could not be released: {e}");
            }
        }
    }

    // ---- incoming messages -------------------------------------------------------

    /// `Err` ends the session: the authenticated peer violated the protocol.
    pub fn on_message(self: &Arc<Self>, s: &Arc<Session>, m: Message, datagram: bool) -> Result<(), String> {
        let h = m.header;
        if h.device_id != s.peer || h.session_id != s.id {
            return Err("message header does not match the session".into());
        }
        match h.msg_type {
            MsgType::Control => match Control::decode(&m.payload) {
                Ok(Control::DatagramProbe) if datagram => {
                    s.send_control(Control::DatagramConfirmed);
                    Ok(())
                }
                Ok(_) if datagram => Err("control message on the datagram channel".into()),
                Ok(c) => self.on_control(s, c),
                Err(ProtocolError::Control) => {
                    // Possibly a newer peer's message; ignoring it is safe.
                    log::debug!("ignoring unknown control message from {}", s.peer.short());
                    Ok(())
                }
                Err(e) => Err(e.to_string()),
            },
            MsgType::SensorBatch => {
                let b = SampleBatch::decode(&m.payload).map_err(|e| e.to_string())?;
                self.on_batch(s, h.stream_id, b, m.payload.len());
                Ok(())
            }
            MsgType::Sound => {
                let b = SoundBlock::decode(&m.payload).map_err(|e| e.to_string())?;
                self.on_sound(s, &h, &b, m.payload);
                Ok(())
            }
            MsgType::Video => {
                let f = VideoFrame::decode(&m.payload).map_err(|e| e.to_string())?;
                self.on_frame(s, &h, &f);
                Ok(())
            }
        }
    }

    fn on_batch(&self, s: &Arc<Session>, stream: StreamId, b: SampleBatch, bytes: usize) {
        let count = b.len() as u64;
        let clock = match lock(&s.rx).get_mut(&stream) {
            None => return,
            Some(r) if r.sound_channels.is_none() => r.clock,
            Some(r) => return r.missing += count,
        };
        // Overlaps appear after a failover; deliver every sample exactly once.
        let (fresh, lost) = {
            let mut p = lock(&self.peers);
            let Some(p) = p.get_mut(&s.peer) else { return };
            let t = p.trackers.entry(stream).or_default();
            let before = t.missing();
            let fresh: Vec<_> = b.samples().iter().map(|x| t.observe(x.sequence).is_new()).collect();
            (fresh, t.missing().saturating_sub(before))
        };
        {
            let mut rx = lock(&s.rx);
            if let Some(r) = rx.get_mut(&stream) {
                r.received += count;
                r.missing += lost;
                r.bytes += bytes as u64;
            }
        }
        self.note_latency(s, clock, b.last().timestamp_ns);
        let deliver = |b: &SampleBatch| {
            self.recorder.offer_batch(StreamKey { device_id: s.peer, stream_id: stream }, b);
            self.handler.on_samples(s.peer, stream, b);
        };
        if fresh.iter().all(|f| *f) {
            return deliver(&b);
        }
        let mut part: Option<SampleBatch> = None;
        for (x, keep) in b.into_samples().into_iter().zip(fresh) {
            if !keep {
                continue;
            }
            let rest = match &mut part {
                Some(p) => p.try_push(x).err(),
                None => Some(x),
            };
            if let Some(x) = rest {
                if let Some(p) = part.take() {
                    deliver(&p);
                }
                part = SampleBatch::new(x).ok();
            }
        }
        if let Some(p) = part {
            deliver(&p);
        }
    }

    fn on_sound(&self, s: &Arc<Session>, h: &Header, b: &SoundBlock, payload: Vec<u8>) {
        let stream = h.stream_id;
        let clock = match lock(&s.rx).get_mut(&stream) {
            None => return,
            Some(r) if r.sound_channels == Some(b.channels as usize) => r.clock,
            // Descriptions overtake queued data, so a changed one is no offence.
            Some(r) => return r.missing += 1,
        };
        let (verdict, lost) = {
            let mut p = lock(&self.peers);
            let Some(p) = p.get_mut(&s.peer) else { return };
            let t = p.trackers.entry(stream).or_default();
            let before = t.missing();
            let v = t.observe(h.sequence);
            (v, t.missing().saturating_sub(before))
        };
        if !verdict.is_new() {
            return;
        }
        if let Some(r) = lock(&s.rx).get_mut(&stream) {
            r.received += 1;
            r.missing += lost;
            r.bytes += payload.len() as u64;
        }
        self.note_latency(s, clock, h.timestamp_ns);
        self.recorder.offer_sound(StreamKey { device_id: s.peer, stream_id: stream }, h.sequence, h.timestamp_ns, &Arc::new(payload));
        let late = verdict == SequenceVerdict::Late;
        self.handler.on_sound(IncomingSound { from: s.peer, stream, sequence: h.sequence, timestamp_ns: h.timestamp_ns, late, block: b });
    }

    fn note_latency(&self, s: &Session, clock: Option<ClockDomain>, ts: u64) {
        let now = now_ns();
        let est = lock(&s.clock);
        // MCU timestamps need the extra clock relation; do not mix domains.
        let Some(e) = est.as_ref().and_then(|c| c.estimate(now)).filter(|e| Some(e.remote_domain) == clock) else { return };
        drop(est);
        let l = (now as i128 - (ts as i128 - e.offset_ns as i128)).max(0) as u64;
        let mut r = lock(&s.rates);
        let old = r.latency_ns.map_or(l, |x| x.0);
        r.latency_ns = Some(((old * 7 + l) / 8, e.uncertainty_ns));
    }

    fn on_frame(&self, s: &Arc<Session>, h: &Header, f: &VideoFrame) {
        let stream = h.stream_id;
        let Some(clock) = lock(&s.rx).get(&stream).map(|r| r.clock) else { return };
        let (verdict, lost) = {
            let mut p = lock(&self.peers);
            let Some(p) = p.get_mut(&s.peer) else { return };
            let t = p.trackers.entry(stream).or_default();
            let before = t.missing();
            let v = t.observe(h.sequence);
            (v, t.missing().saturating_sub(before))
        };
        // A frame older than one already delivered cannot be decoded any more.
        if !verdict.is_new() || verdict == SequenceVerdict::Late {
            return;
        }
        if let Some(r) = lock(&s.rx).get_mut(&stream) {
            r.received += 1;
            r.missing += lost;
            r.bytes += f.data.len() as u64;
        }
        self.note_latency(s, clock, h.timestamp_ns);
        let keyframe = h.flags & flags::KEYFRAME != 0;
        let discontinuity = matches!(verdict, SequenceVerdict::Gap { .. });
        if discontinuity && !keyframe {
            s.request_keyframe(stream);
        }
        let key = StreamKey { device_id: s.peer, stream_id: stream };
        if keyframe {
            if let Some(params) = self.wire_params(s.peer, stream) {
                let config = parameter_sets(f);
                self.recorder.offer_video_config(key, params, f.rotation_deg, &config);
            }
        }
        self.recorder.offer_frame(key, h.sequence, h.timestamp_ns, keyframe, &f.data);
        self.handler.on_frame(IncomingFrame {
            from: s.peer,
            stream,
            sequence: h.sequence,
            timestamp_ns: h.timestamp_ns,
            keyframe,
            codec_config: h.flags & flags::CODEC_CONFIG != 0,
            discontinuity,
            frame: f,
        });
    }

    fn wire_params(&self, device: DeviceId, stream: StreamId) -> Option<VideoParams> {
        let id = stream.0 & !CAMERA_STREAM_BASE;
        lock(&self.registry).get(&device)?.info.cameras.iter().find(|c| c.camera_id == id).map(|c| c.params)
    }

    fn on_control(self: &Arc<Self>, s: &Arc<Session>, c: Control) -> Result<(), String> {
        let device = s.peer;
        let changed = lock(&self.registry).apply(device, &c).map_err(|e| e.to_string())?;
        if changed {
            self.emit(Event::DeviceChanged(device));
        }
        let reply = |id: u32, r: Result<(), (ErrorCode, String)>| {
            s.send_control(match r {
                Ok(()) => Control::Ack { request_id: id },
                Err((code, detail)) => Control::Nack { request_id: id, code, detail },
            });
        };
        match c {
            Control::Capabilities(info) => {
                lock(&self.registry).set_connection(&device, ConnectionState::Connected);
                let domain = if info.kind == DeviceKind::Android { ClockDomain::AndroidElapsedRealtime } else { ClockDomain::LinuxBoottime };
                lock(&s.clock).get_or_insert_with(|| ClockEstimator::new(domain));
                let mut p = lock(&self.peers);
                if let Some(p) = p.get_mut(&device) {
                    if p.instance != info.instance_id {
                        p.instance = info.instance_id;
                        p.trackers.clear();
                    }
                }
            }
            Control::SensorUpsert { sensor, .. } => {
                // A wanted stream may have become possible.
                let stream = StreamId::for_sensor(sensor.sensor_id);
                let usable = matches!(sensor.availability, Availability::Available | Availability::Active | Availability::Inactive);
                if usable && !lock(&s.rx).contains_key(&stream) {
                    let spec = lock(&self.peers).get(&device).and_then(|p| p.wants.get(&stream).cloned());
                    if let Some(spec) = spec {
                        let request_id = self.next_request.fetch_add(1, Relaxed);
                        s.send_control(Control::Subscribe { request_id, spec });
                    }
                }
            }
            Control::Subscribe { request_id, spec } => reply(request_id, self.on_subscribe(s, &spec)),
            Control::Unsubscribe { request_id, stream_id } => {
                self.close_outgoing(s, stream_id, CloseReason::Requested);
                if let Some(id) = stream_id.sensor() {
                    let _ = self.demand(id, Demand::Subscriber(device), None);
                }
                reply(request_id, Ok(()));
            }
            Control::StreamOpen { stream_id, spec, clock, simulated } => self.on_stream_open(s, stream_id, &spec, clock, simulated)?,
            Control::StreamClose { stream_id, reason } => {
                if lock(&s.rx).remove(&stream_id).is_some() {
                    self.emit(Event::StreamClosed { device, stream: stream_id, reason });
                }
            }
            Control::ConfigureSensor { request_id, sensor_id, enabled, rate_hz } => {
                let r = if !self.permissions.configure_sensors {
                    Err((ErrorCode::Unsupported, "remote sensor configuration is disabled".into()))
                } else {
                    let rate = enabled.then(|| rate_hz.unwrap_or(1.0));
                    self.demand(sensor_id, Demand::RemoteConfig(device), rate).map(|_| ()).map_err(nack)
                };
                reply(request_id, r);
            }
            Control::Nack { request_id, code, detail } => self.emit(Event::RequestFailed { device, request_id, code, detail }),
            Control::TimeRequest { t1 } => s.send_control(Control::TimeResponse { t1, t2: now_ns(), t3: 0 }),
            Control::TimeResponse { t1, t2, t3 } => {
                let t4 = now_ns();
                if let Some(c) = lock(&s.clock).as_mut() {
                    c.add(t1, t2, t3, t4);
                }
            }
            Control::DatagramOffer { port } => s.on_datagram_offer(port),
            Control::DatagramConfirmed => {
                if s.on_datagram_confirmed() {
                    self.emit(Event::DatagramPath { device, up: true });
                }
            }
            Control::StreamReports(r) => {
                if s.on_reports(&r).is_some() {
                    for c in r.iter().filter(|r| r.stream_id.is_camera()) {
                        self.emit_bitrate(c.stream_id);
                    }
                }
            }
            Control::KeyframeRequest { stream_id } if stream_id.is_camera() => {
                self.emit(Event::KeyframeNeeded { camera_id: stream_id.0 & !CAMERA_STREAM_BASE });
            }
            Control::Recording { request_id, command } => reply(request_id, self.on_recording_command(command)),
            Control::RecordingStatus(status) => {
                if let Some(p) = lock(&self.peers).get_mut(&device) {
                    p.recording = Some(status.clone());
                }
                self.emit(Event::RemoteRecording { device, status });
            }
            Control::Bye { reason } => {
                if matches!(reason, ByeReason::Unpaired | ByeReason::UserRequest) {
                    // Deliberate: do not fight the other side's decision.
                    if let Some(sup) = lock(&self.peers).get_mut(&device).and_then(|p| p.supervisor.take()) {
                        sup.stop();
                    }
                }
                s.close(&format!("peer ended the session: {reason:?}"));
            }
            Control::DatagramProbe => return Err("datagram probe on the reliable channel".into()),
            Control::ClockRelation { domain, offset_ns, uncertainty_ns } => {
                if let Some(p) = lock(&self.peers).get_mut(&device) {
                    p.clocks.insert(domain, (offset_ns, uncertainty_ns));
                }
            }
            Control::Ack { .. }
            | Control::KeyframeRequest { .. }
            | Control::SensorRemoved { .. }
            | Control::CameraUpsert { .. }
            | Control::CameraRemoved { .. }
            | Control::Health(_) => {}
        }
        Ok(())
    }

    /// All receivers share one encoder, so the slowest one sets the rate.
    fn emit_bitrate(&self, stream: StreamId) {
        let Some(p) = self.publisher(stream) else { return };
        let min = lock(&p).sessions.iter().map(|s| s.video_target_bps()).min();
        if let Some(bps) = min {
            self.emit(Event::VideoBitrate { camera_id: stream.0 & !CAMERA_STREAM_BASE, bps });
        }
    }

    fn on_subscribe(&self, s: &Arc<Session>, spec: &StreamSpec) -> Result<(), (ErrorCode, String)> {
        if !self.permissions.subscribe {
            return Err((ErrorCode::Unsupported, "remote subscriptions are disabled on this device".into()));
        }
        let stream = spec_stream(spec);
        match spec {
            StreamSpec::Sensor { sensor_id, rate_hz } => {
                let a = lock(&self.caps).sensor(*sensor_id).map(|d| (d.availability, d.error.clone()));
                match a {
                    None => return Err((ErrorCode::UnknownSensor, format!("no sensor {sensor_id}"))),
                    Some((Availability::Unsupported, _)) => return Err((ErrorCode::Unsupported, "sensor is unsupported".into())),
                    Some((Availability::TemporarilyUnavailable, e)) => {
                        return Err((ErrorCode::Unavailable, e.unwrap_or_else(|| "sensor is unavailable".into())));
                    }
                    Some(_) => {}
                }
                self.demand(*sensor_id, Demand::Subscriber(s.peer), Some(*rate_hz)).map_err(nack)?;
            }
            StreamSpec::Video { camera_id, .. } => {
                // The camera is only ever switched on locally, by its user.
                let active = lock(&self.caps).camera(*camera_id).map(|c| c.availability == Availability::Active);
                if active != Some(true) {
                    return Err((ErrorCode::Unavailable, "camera is not active".into()));
                }
            }
        }
        self.open_outgoing(s, stream).map_err(nack)
    }

    fn on_stream_open(&self, s: &Arc<Session>, stream: StreamId, spec: &StreamSpec, clock: ClockDomain, simulated: bool) -> Result<(), String> {
        if spec_stream(spec) != stream {
            return Err("stream id does not match its description".into());
        }
        let info = {
            let reg = lock(&self.registry);
            let Some(d) = reg.get(&s.peer) else { return Err("stream before capabilities".into()) };
            let media = match spec {
                StreamSpec::Sensor { sensor_id, .. } => {
                    let Some(x) = d.info.sensors.iter().find(|x| x.sensor_id == *sensor_id) else {
                        return Ok(()); // removed in the meantime
                    };
                    if x.simulated != simulated {
                        return Err("simulated flag differs from the sensor description".into());
                    }
                    StreamMedia::Sensor(Box::new(x.clone()))
                }
                StreamSpec::Video { params, .. } => StreamMedia::Video(*params),
            };
            StreamInfo {
                key: StreamKey { device_id: s.peer, stream_id: stream },
                device_name: d.info.name.clone(),
                device_kind: d.info.kind,
                origin: Origin::Remote,
                media,
                clock,
                simulated,
                instance_id: d.info.instance_id,
            }
        };
        let sound_channels = match &info.media {
            StreamMedia::Sensor(d) if d.is_sound() => Some(d.channels.len()),
            _ => None,
        };
        self.recorder.describe(info);
        let new = lock(&s.rx).insert(stream, RxStream { clock: Some(clock), sound_channels, ..Default::default() }).is_none();
        if new {
            self.emit(Event::StreamOpened { device: s.peer, stream });
        }
        Ok(())
    }

    fn on_recording_command(&self, c: RecordingCommand) -> Result<(), (ErrorCode, String)> {
        if !self.permissions.control_recording {
            return Err((ErrorCode::Unsupported, "remote recording control is disabled".into()));
        }
        let start = |streams: &[StreamId]| {
            let mut sel = Selection::mode(if streams.is_empty() { Mode::Uplink } else { Mode::Selected });
            sel.streams = streams.iter().map(|s| StreamKey { device_id: self.device_id, stream_id: *s }).collect();
            self.start_recording(sel)
        };
        let r = match &c {
            RecordingCommand::Start { streams } => start(streams),
            RecordingCommand::Stop => {
                self.recorder.set_clocks(self.clock_records());
                self.recorder.stop()
            }
            RecordingCommand::Restart => self.restart_recording(),
        };
        self.broadcast_recording();
        r.map(|_| ()).map_err(|e| {
            use sb_recorder::RecorderError::*;
            let code = match e {
                AlreadyRecording | NotRecording => ErrorCode::InvalidRequest,
                StorageLow { .. } | Io(_) => ErrorCode::StorageUnavailable,
                _ => ErrorCode::Internal,
            };
            (code, e.to_string())
        })
    }

    // Clock relations are refreshed every second, but even the shortest
    // recording needs them, so they are also captured at both ends.
    fn start_recording(&self, s: Selection) -> Result<String, sb_recorder::RecorderError> {
        let name = self.recorder.start(s, lock(&self.recorder_config).clone())?;
        self.recorder.set_clocks(self.clock_records());
        Ok(name)
    }
    fn restart_recording(&self) -> Result<String, sb_recorder::RecorderError> {
        self.recorder.set_clocks(self.clock_records());
        let name = self.recorder.restart()?;
        self.recorder.set_clocks(self.clock_records());
        Ok(name)
    }

    fn broadcast_recording(&self) {
        let r = self.recorder.status();
        self.broadcast(&Control::RecordingStatus(RemoteRecordingStatus {
            state: match r.state {
                RecorderState::Off => RecordingState::Off,
                RecorderState::Recording => RecordingState::Recording,
                RecorderState::Finalizing => RecordingState::Finalizing,
                RecorderState::Failed => RecordingState::Failed,
            },
            session_name: r.session,
            streams: r.streams.iter().filter(|s| s.error.is_none()).map(|s| s.key.stream_id).collect(),
            bytes_written: r.bytes,
            dropped: r.dropped,
            free_bytes: r.free_bytes,
            error: r.error,
        }));
    }

    // ---- periodic work -------------------------------------------------------------

    fn housekeeping(&self) {
        let mut last_state = RecorderState::Off;
        let mut tick = 0u32;
        while !self.stopping() {
            std::thread::sleep(Duration::from_millis(250));
            tick = tick.wrapping_add(1);
            for k in self.recorder.take_keyframe_requests() {
                if k.device_id == self.device_id {
                    self.emit(Event::KeyframeNeeded { camera_id: k.stream_id.0 & !CAMERA_STREAM_BASE });
                } else if let Ok(s) = self.session(k.device_id) {
                    s.request_keyframe(k.stream_id);
                }
            }
            if tick.is_multiple_of(4) {
                self.recorder.set_clocks(self.clock_records());
                self.prune_demands();
            }
            if self.permissions.control_recording {
                let state = self.recorder.status().state;
                if state != last_state || (state == RecorderState::Recording && tick.is_multiple_of(8)) {
                    last_state = state;
                    self.broadcast_recording();
                }
            }
        }
    }

    /// Every known clock relative to this device's: `domain = local + offset`.
    fn clock_records(&self) -> Vec<ClockRecord> {
        let now = now_ns();
        let mut v = vec![];
        let mut add = |device_id, domain, (offset_ns, uncertainty_ns), drift_ppm, more: &BTreeMap<ClockDomain, (i64, u64)>| {
            v.push(ClockRecord { device_id, domain, offset_ns, uncertainty_ns, drift_ppm, measured_at_ns: now });
            v.extend(more.iter().map(|(domain, (o, u))| ClockRecord {
                device_id,
                domain: *domain,
                offset_ns: i64::saturating_sub(offset_ns, *o),
                uncertainty_ns: u64::saturating_add(uncertainty_ns, *u),
                drift_ppm: None,
                measured_at_ns: now,
            }));
        };
        add(self.device_id, self.clock, (0, 0), None, &lock(&self.clocks));
        for (id, p) in lock(&self.peers).iter() {
            let est = p.session.as_ref().and_then(|s| lock(&s.clock).as_ref().and_then(|c| c.estimate(now)));
            if let Some(e) = est {
                add(*id, e.remote_domain, (e.offset_ns, e.uncertainty_ns), e.drift_ppm, &p.clocks);
            }
        }
        v
    }

    /// Stop sensors whose subscriber is gone for good, or did not renew its
    /// subscription after reconnecting.
    fn prune_demands(&self) {
        let mut stale: Vec<(DeviceId, HashSet<StreamId>)> = Vec::new();
        for (id, p) in lock(&self.peers).iter() {
            match (&p.session, p.lost_at) {
                (Some(s), _) if s.started.elapsed() > Duration::from_secs(5) => {
                    let live = self.publishers.read().unwrap_or_else(|e| e.into_inner());
                    stale.push((*id, live.keys().copied().filter(|k| s.sends(*k)).collect()));
                }
                (None, Some(t)) if t.elapsed() > self.tuning.demand_grace => stale.push((*id, HashSet::new())),
                _ => {}
            }
        }
        for (device, live) in stale {
            let gone: Vec<_> = lock(&self.demands)
                .iter()
                .filter(|(id, d)| d.contains_key(&Demand::Subscriber(device)) && !live.contains(&StreamId::for_sensor(**id)))
                .map(|(id, _)| *id)
                .collect();
            for id in gone {
                let _ = self.demand(id, Demand::Subscriber(device), None);
            }
        }
    }
}

fn nack(e: CoreError) -> (ErrorCode, String) {
    let code = match &e {
        CoreError::Registry(sb_registry::RegistryError::UnknownSensor(_)) => ErrorCode::UnknownSensor,
        CoreError::Registry(sb_registry::RegistryError::UnknownCamera(_)) => ErrorCode::UnknownStream,
        CoreError::Controller(_) => ErrorCode::Unavailable,
        CoreError::Invalid(_) => ErrorCode::InvalidRequest,
        _ => ErrorCode::Internal,
    };
    (code, e.to_string())
}

/// SPS and PPS found in a keyframe, in Annex-B form. Empty for MJPEG.
fn parameter_sets(f: &VideoFrame) -> Vec<u8> {
    let mut out = Vec::new();
    if f.codec == VideoCodec::H264 {
        for n in fmp4::split_annex_b(&f.data).into_iter().filter(|n| matches!(n[0] & 0x1f, 7 | 8)) {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(n);
        }
    }
    out
}
