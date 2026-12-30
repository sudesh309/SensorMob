//! A phone without Android: the real core, SIMULATED sensors and camera.
//! Used by the daemon tests and, as a command, to try real boards.

use sb_core::*;
use sb_protocol::*;
use sb_recorder::{DiskProbe, RecorderConfig};
use sb_transport::{connect_tcp, Link, LinkProvider};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Tcp(pub SocketAddr);
impl LinkProvider for Tcp {
    fn kind(&self) -> TransportKind {
        TransportKind::Wifi
    }
    fn connect(&self) -> std::io::Result<Link> {
        connect_tcp(self.0, Duration::from_secs(3))
    }
}

#[derive(Default)]
pub struct Received {
    pub samples: Mutex<HashMap<StreamId, Vec<Sample>>>,
    pub events: Mutex<Vec<Event>>,
}

impl NodeHandler for Received {
    fn on_event(&self, e: Event) {
        self.events.lock().unwrap().push(e);
    }
    fn on_samples(&self, _: DeviceId, s: StreamId, b: &SampleBatch) {
        self.samples.lock().unwrap().entry(s).or_default().extend_from_slice(b.samples());
    }
    fn set_sensor_demand(&self, _: SensorId, r: Option<f64>) -> Result<f64, String> {
        Ok(r.unwrap_or(0.0))
    }
}

pub struct Phone {
    pub node: Node,
    pub got: Arc<Received>,
}

impl Phone {
    /// State (identity, trust, recordings) is kept in `dir`.
    pub fn new(dir: &Path) -> Result<Self, CoreError> {
        std::fs::create_dir_all(dir)?;
        let got = Arc::new(Received::default());
        let node = Node::new(
            NodeConfig {
                name: "Simulated phone".into(),
                kind: DeviceKind::Simulator,
                software_version: env!("CARGO_PKG_VERSION").into(),
                identity: Identity::load_or_create(&dir.join("identity.bin"))?,
                trust: TrustStore::open(&dir.join("trust.json"))?,
                recordings_dir: dir.join("recordings"),
                recorder: RecorderConfig { min_free_bytes: 0, ..Default::default() },
                storage: Arc::new(DiskProbe),
                permissions: PeerPermissions::default(),
                clock: ClockDomain::LinuxBoottime,
                tuning: Tuning { reconnect_min: Duration::from_millis(100), ..Default::default() },
            },
            got.clone(),
        )?;
        node.listen(SocketAddr::from(([0, 0, 0, 0], 0)))?; // provides the UDP socket
        let s = SensorDescriptor {
            sensor_id: SensorId(1),
            kind: SensorKind::Accelerometer,
            name: "Simulated accelerometer".into(),
            vendor: None,
            version: None,
            unit: "m/s^2".into(),
            data_type: DataType::F32,
            channels: ["x", "y", "z"].map(String::from).to_vec(),
            range_min: None,
            range_max: None,
            resolution: None,
            power_ma: None,
            rates: RateSupport::range(1.0, 500.0),
            current_rate_hz: None,
            method: AcquisitionMethod::Simulated,
            clock: ClockDomain::LinuxBoottime,
            availability: Availability::Available,
            error: None,
            simulated: true,
        };
        node.upsert_sensor(s)?;
        Ok(Self { node, got })
    }

    pub fn pair(&self, at: SocketAddr, code: &str) -> Result<DeviceId, CoreError> {
        self.node.pair(Tcp(at).connect()?, PairingCode::parse(code)?)
    }

    pub fn connect(&self, device: DeviceId, at: SocketAddr) -> Result<(), CoreError> {
        self.node.connect(device, vec![Arc::new(Tcp(at))])
    }

    pub fn info(&self, d: DeviceId) -> Option<DeviceInfo> {
        self.node.remote_device(d).map(|r| r.info)
    }
    pub fn sensor(&self, d: DeviceId, name: &str) -> Option<SensorDescriptor> {
        self.info(d)?.sensors.into_iter().find(|s| s.name.contains(name))
    }
    pub fn subscribe(&self, d: DeviceId, s: SensorId, rate_hz: f64) -> Result<u32, CoreError> {
        self.node.subscribe(d, StreamSpec::Sensor { sensor_id: s, rate_hz })
    }
    pub fn samples(&self, s: SensorId) -> Vec<Sample> {
        self.got.samples.lock().unwrap().get(&StreamId::for_sensor(s)).cloned().unwrap_or_default()
    }
    pub fn count(&self, s: SensorId) -> usize {
        self.got.samples.lock().unwrap().get(&StreamId::for_sensor(s)).map_or(0, Vec::len)
    }
    pub fn connected(&self, d: DeviceId) -> bool {
        self.node.peers().iter().any(|p| p.device == d && p.state == ConnectionState::Connected)
    }

    /// Sensor 2, stereo.
    pub fn add_microphone(&self) -> Result<(), CoreError> {
        let s = self.node.device_info().sensors.into_iter().find(|s| s.sensor_id == SensorId(1)).ok_or(CoreError::Invalid("no template"))?;
        self.node.upsert_sensor(SensorDescriptor {
            sensor_id: SensorId(2),
            kind: SensorKind::Microphone,
            name: "Simulated microphone".into(),
            unit: String::new(),
            data_type: DataType::I16,
            channels: ["left", "right"].map(String::from).to_vec(),
            rates: RateSupport { discrete_hz: vec![16_000.0, 48_000.0], ..Default::default() },
            current_rate_hz: None,
            availability: Availability::Available,
            ..s
        })
    }

    /// Camera stand-in. `data` passed to [`Node::publish_frame`] is up to the caller.
    pub fn add_camera(&self) -> Result<(), CoreError> {
        self.node.upsert_camera(CameraDescriptor {
            camera_id: 0,
            name: "Simulated camera".into(),
            front_facing: false,
            params: VideoParams { codec: VideoCodec::H264, width: 320, height: 240, fps: 30, bitrate_bps: 1_000_000 },
            hardware_encoder: None,
            clock: ClockDomain::LinuxBoottime,
            availability: Availability::Active,
            simulated: true,
        })
    }
}

/// Test helper: poll until `f` holds.
pub fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(20), "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}
