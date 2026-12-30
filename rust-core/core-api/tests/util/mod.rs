#![allow(dead_code, clippy::type_complexity)]
//! In-process test rig: real nodes, real sockets on loopback, simulated data.

use sb_core::*;
use sb_protocol::*;
use sb_recorder::{DiskProbe, RecorderConfig};
use sb_transport::{connect_tcp, link_from_tcp, Link, LinkProvider};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

pub const LOOPBACK: ([u8; 4], u16) = ([127, 0, 0, 1], 0);

#[derive(Default)]
pub struct Log {
    pub events: Mutex<Vec<Event>>,
    pub samples: Mutex<HashMap<(DeviceId, StreamId), Vec<Sample>>>,
    pub frames: Mutex<Vec<(u64, u64, bool, bool, Vec<u8>)>>,
    /// Sequence, time, late, block.
    pub sound: Mutex<Vec<(u64, u64, bool, SoundBlock)>>,
    pub demand: Mutex<HashMap<SensorId, Option<f64>>>,
    pub demand_changes: Mutex<Vec<(SensorId, Option<f64>)>>,
    pub refuse_demand: AtomicBool,
}

impl NodeHandler for Log {
    fn on_event(&self, e: Event) {
        self.events.lock().unwrap().push(e);
    }
    fn on_samples(&self, from: DeviceId, stream: StreamId, b: &SampleBatch) {
        self.samples.lock().unwrap().entry((from, stream)).or_default().extend_from_slice(b.samples());
    }
    fn on_frame(&self, f: IncomingFrame<'_>) {
        self.frames.lock().unwrap().push((f.sequence, f.timestamp_ns, f.keyframe, f.discontinuity, f.frame.data.clone()));
    }
    fn on_sound(&self, s: IncomingSound<'_>) {
        self.sound.lock().unwrap().push((s.sequence, s.timestamp_ns, s.late, s.block.clone()));
    }
    fn set_sensor_demand(&self, s: SensorId, r: Option<f64>) -> Result<f64, String> {
        if self.refuse_demand.load(Ordering::Relaxed) {
            return Err("bus error".into());
        }
        self.demand.lock().unwrap().insert(s, r);
        self.demand_changes.lock().unwrap().push((s, r));
        Ok(r.unwrap_or(0.0))
    }
}

pub struct Rig {
    pub node: Arc<Node>,
    pub log: Arc<Log>,
    pub dir: tempfile::TempDir,
    pub addr: SocketAddr,
}

pub fn tuning() -> Tuning {
    Tuning {
        reconnect_min: Duration::from_millis(50),
        reconnect_max: Duration::from_millis(200),
        handshake_burst: 1000,
        upgrade_interval: Duration::from_millis(300),
        ..Default::default()
    }
}

pub fn rig_with(kind: DeviceKind, tuning: Tuning, identity: Identity, trust: TrustStore) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let log = Arc::new(Log::default());
    let phone = kind == DeviceKind::Android;
    let node = Node::new(
        NodeConfig {
            name: format!("{kind:?}"),
            kind,
            software_version: "test".into(),
            identity,
            trust,
            recordings_dir: dir.path().join("recordings"),
            recorder: RecorderConfig { min_free_bytes: 0, ..Default::default() },
            storage: Arc::new(DiskProbe),
            permissions: PeerPermissions { subscribe: !phone, configure_sensors: !phone, control_recording: !phone },
            clock: if phone { ClockDomain::AndroidElapsedRealtime } else { ClockDomain::LinuxBoottime },
            tuning,
        },
        log.clone(),
    )
    .unwrap();
    let addr = node.listen(SocketAddr::from(LOOPBACK)).unwrap();
    Rig { node: Arc::new(node), log, dir, addr }
}

pub fn rig(kind: DeviceKind) -> Rig {
    rig_with(kind, tuning(), Identity::generate().unwrap(), TrustStore::in_memory())
}

pub struct Tcp(pub SocketAddr);
impl LinkProvider for Tcp {
    fn kind(&self) -> TransportKind {
        TransportKind::Wifi
    }
    fn connect(&self) -> std::io::Result<Link> {
        connect_tcp(self.0, Duration::from_secs(2))
    }
}

/// A TCP relay whose "cable" can be pulled. Reports itself as `kind`.
pub struct Relay {
    pub kind: TransportKind,
    target: SocketAddr,
    pub up: AtomicBool,
    pub flip_byte: AtomicBool,
    live: Mutex<Vec<TcpStream>>,
    me: Weak<Relay>,
}
impl Relay {
    pub fn new(target: SocketAddr, kind: TransportKind) -> Arc<Self> {
        Arc::new_cyclic(|me| Relay { kind, target, up: AtomicBool::new(true), flip_byte: AtomicBool::new(false), live: Mutex::default(), me: me.clone() })
    }
    pub fn cut(&self) {
        self.up.store(false, Ordering::Relaxed);
        for s in self.live.lock().unwrap().drain(..) {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }
    pub fn restore(&self) {
        self.up.store(true, Ordering::Relaxed);
    }
    fn pump(&self, mut from: TcpStream, mut to: TcpStream) {
        let me = self.me.upgrade().unwrap();
        std::thread::spawn(move || {
            let mut b = [0u8; 4096];
            while let Ok(n @ 1..) = from.read(&mut b) {
                if n > 40 && me.flip_byte.swap(false, Ordering::Relaxed) {
                    b[n - 1] ^= 1;
                }
                if to.write_all(&b[..n]).is_err() {
                    break;
                }
            }
            let _ = to.shutdown(std::net::Shutdown::Both);
        });
    }
}
impl LinkProvider for Relay {
    fn kind(&self) -> TransportKind {
        self.kind
    }
    fn connect(&self) -> std::io::Result<Link> {
        if !self.up.load(Ordering::Relaxed) {
            return Err(std::io::ErrorKind::HostUnreachable.into());
        }
        let l = TcpListener::bind(SocketAddr::from(LOOPBACK))?;
        let near = TcpStream::connect(l.local_addr()?)?;
        let (mid, _) = l.accept()?;
        let far = TcpStream::connect(self.target)?;
        for s in [&mid, &far, &near] {
            s.set_nodelay(true)?;
        }
        self.live.lock().unwrap().extend([mid.try_clone()?, far.try_clone()?]);
        self.pump(mid.try_clone()?, far.try_clone()?);
        self.pump(far, mid);
        let mut link = link_from_tcp(near)?;
        link.kind = self.kind;
        link.peer_addr = None;
        Ok(link)
    }
}

pub fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(15), "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl Rig {
    pub fn id(&self) -> DeviceId {
        self.node.device_id()
    }
    pub fn pair_with(&self, other: &Rig) {
        let code = other.node.open_pairing(Duration::from_secs(60)).unwrap();
        let shown = PairingCode::parse(&code.display()).unwrap();
        assert_eq!(self.node.pair(Tcp(other.addr).connect().unwrap(), shown).unwrap(), other.id());
        wait("responder trust", || other.node.trusted().iter().any(|p| p.device_id == self.id()));
    }
    pub fn connect(&self, other: &Rig) {
        self.connect_via(other, vec![Arc::new(Tcp(other.addr))]);
    }
    pub fn connect_via(&self, other: &Rig, via: Vec<Arc<dyn LinkProvider>>) {
        self.node.connect(other.id(), via).unwrap();
        wait("connection", || self.connected(other) && other.connected(self));
        wait("capabilities", || self.node.remote_device(other.id()).is_some() && other.node.remote_device(self.id()).is_some());
    }
    pub fn peer(&self, other: &Rig) -> PeerStatus {
        self.node.peers().into_iter().find(|p| p.device == other.id()).unwrap()
    }
    pub fn connected(&self, other: &Rig) -> bool {
        self.peer(other).state == ConnectionState::Connected
    }
    pub fn add_sensor(&self, id: u32) {
        self.node.upsert_sensor(sensor(id)).unwrap();
    }
    pub fn publish(&self, id: u32, n: u64) {
        self.node.publish(SensorId(id), 1000 * n + 7, 3, SampleValues::F32(vec![n as f32])).unwrap();
    }
    pub fn got(&self, from: &Rig, id: u32) -> Vec<Sample> {
        self.log.samples.lock().unwrap().get(&(from.id(), StreamId(id))).cloned().unwrap_or_default()
    }
    pub fn count(&self, from: &Rig, id: u32) -> usize {
        self.log.samples.lock().unwrap().get(&(from.id(), StreamId(id))).map_or(0, Vec::len)
    }
    pub fn saw(&self, f: impl Fn(&Event) -> bool) -> bool {
        self.log.events.lock().unwrap().iter().any(f)
    }
    pub fn subscribe(&self, to: &Rig, id: u32) {
        let spec = StreamSpec::Sensor { sensor_id: SensorId(id), rate_hz: 100.0 };
        self.node.subscribe(to.id(), spec).unwrap();
        wait("subscription", || to.peer(self).outgoing.contains(&StreamId(id)));
    }
}

pub fn sensor(id: u32) -> SensorDescriptor {
    SensorDescriptor {
        sensor_id: SensorId(id),
        kind: SensorKind::Temperature,
        name: format!("sim {id}"),
        vendor: None,
        version: None,
        unit: "degC".into(),
        data_type: DataType::F32,
        channels: vec!["value".into()],
        range_min: None,
        range_max: None,
        resolution: None,
        power_ma: None,
        rates: RateSupport::range(0.1, 1000.0),
        current_rate_hz: None,
        method: AcquisitionMethod::Simulated,
        clock: ClockDomain::LinuxBoottime,
        availability: Availability::Available,
        error: None,
        simulated: true,
    }
}

pub fn microphone(id: u32) -> SensorDescriptor {
    SensorDescriptor {
        kind: SensorKind::Microphone,
        name: format!("sim microphone {id}"),
        unit: String::new(),
        data_type: DataType::I16,
        channels: vec!["left".into(), "right".into()],
        rates: RateSupport { discrete_hz: vec![16_000.0, 48_000.0], ..Default::default() },
        ..sensor(id)
    }
}

pub fn camera() -> CameraDescriptor {
    CameraDescriptor {
        camera_id: 0,
        name: "sim camera".into(),
        front_facing: false,
        params: VideoParams { codec: VideoCodec::H264, width: 320, height: 240, fps: 30, bitrate_bps: 4_000_000 },
        hardware_encoder: None,
        clock: ClockDomain::AndroidElapsedRealtime,
        availability: Availability::Active,
        simulated: true,
    }
}
