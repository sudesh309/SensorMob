//! Plain records and enums that cross the language border.

use sb_core::*;
use sb_protocol as p;
use sb_protocol::{DeviceId, SensorId, StreamId};
use sb_recorder as rec;

/// Mirrors a core enum one to one; the compiler checks completeness.
macro_rules! mirror {
    ($(#[$m:meta])* $name:ident = $core:ty { $($v:ident),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
        pub enum $name { $($v),+ }
        impl From<$core> for $name {
            fn from(c: $core) -> Self { match c { $(<$core>::$v => Self::$v),+ } }
        }
        impl From<$name> for $core {
            fn from(c: $name) -> Self { match c { $($name::$v => <$core>::$v),+ } }
        }
    };
}

mirror!(DeviceType = p::DeviceKind { Android, RaspberryPi, ArduinoUnoQ, GenericLinux, Simulator });
mirror!(ValueType = p::DataType { F32, F64, I32, I64, I16 });
mirror!(SensorState = p::Availability { Available, Active, Inactive, Unsupported, TemporarilyUnavailable, Faulted });
mirror!(ClockSource = p::ClockDomain { AndroidElapsedRealtime, LinuxBoottime, McuUptime });
mirror!(Acquisition = p::AcquisitionMethod {
    AndroidSensorManager, AndroidLocation, LinuxGpio, LinuxI2c, LinuxSpi, LinuxUart, LinuxIio, LinuxHwmon,
    ExternalAdc, McuAdc, McuGpio, McuI2c, McuSpi, ExternalProducer, Simulated, AndroidAudioRecord,
});
mirror!(Transport = TransportKind { Wifi, BluetoothClassic, BluetoothLe });
mirror!(LinkState = ConnectionState { Disconnected, Connecting, Connected, Reconnecting, Failed });
mirror!(RecordMode = rec::Mode { Uplink, Downlink, Bidirectional, SensorOnly, CameraOnly, Full, Selected });
mirror!(RecordState = rec::RecorderState { Off, Recording, Finalizing, Failed });
mirror!(RemoteRecordState = p::RecordingState { Off, Recording, Finalizing, Failed });
mirror!(Qos = TelemetryQos { Reliable, LowLatency });

/// Kinds with an established meaning; anything else is `Other` plus text.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SensorType {
    Accelerometer,
    Gyroscope,
    Magnetometer,
    RotationVector,
    LinearAcceleration,
    Gravity,
    Pressure,
    AmbientLight,
    Proximity,
    Location,
    Temperature,
    Humidity,
    Voltage,
    Current,
    Power,
    Frequency,
    FanSpeed,
    DigitalInput,
    AnalogInput,
    Microphone,
    Other { name: String },
}

macro_rules! sensor_types {
    ($($v:ident),+ $(,)?) => {
        impl From<p::SensorKind> for SensorType {
            fn from(k: p::SensorKind) -> Self {
                match k { $(p::SensorKind::$v => Self::$v,)+ p::SensorKind::Other(name) => Self::Other { name } }
            }
        }
        impl From<SensorType> for p::SensorKind {
            fn from(k: SensorType) -> Self {
                match k { $(SensorType::$v => Self::$v,)+ SensorType::Other { name } => Self::Other(name) }
            }
        }
    };
}
sensor_types!(
    Accelerometer, Gyroscope, Magnetometer, RotationVector, LinearAcceleration, Gravity, Pressure, AmbientLight, Proximity,
    Location, Temperature, Humidity, Voltage, Current, Power, Frequency, FanSpeed, DigitalInput, AnalogInput, Microphone,
);

/// Null means the platform does not report the value.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SensorInfo {
    pub id: u32,
    pub kind: SensorType,
    pub name: String,
    pub vendor: Option<String>,
    pub version: Option<u32>,
    pub unit: String,
    pub value_type: ValueType,
    pub channels: Vec<String>,
    pub range_min: Option<f64>,
    pub range_max: Option<f64>,
    pub resolution: Option<f64>,
    pub power_ma: Option<f64>,
    pub min_rate_hz: Option<f64>,
    pub max_rate_hz: Option<f64>,
    pub discrete_rates_hz: Vec<f64>,
    pub current_rate_hz: Option<f64>,
    pub method: Acquisition,
    pub clock: ClockSource,
    pub state: SensorState,
    pub error: Option<String>,
    pub simulated: bool,
}

impl From<p::SensorDescriptor> for SensorInfo {
    fn from(d: p::SensorDescriptor) -> Self {
        Self {
            id: d.sensor_id.0,
            kind: d.kind.into(),
            name: d.name,
            vendor: d.vendor,
            version: d.version,
            unit: d.unit,
            value_type: d.data_type.into(),
            channels: d.channels,
            range_min: d.range_min,
            range_max: d.range_max,
            resolution: d.resolution,
            power_ma: d.power_ma,
            min_rate_hz: d.rates.min_hz,
            max_rate_hz: d.rates.max_hz,
            discrete_rates_hz: d.rates.discrete_hz,
            current_rate_hz: d.current_rate_hz,
            method: d.method.into(),
            clock: d.clock.into(),
            state: d.availability.into(),
            error: d.error,
            simulated: d.simulated,
        }
    }
}

impl From<SensorInfo> for p::SensorDescriptor {
    fn from(d: SensorInfo) -> Self {
        Self {
            sensor_id: SensorId(d.id),
            kind: d.kind.into(),
            name: d.name,
            vendor: d.vendor,
            version: d.version,
            unit: d.unit,
            data_type: d.value_type.into(),
            channels: d.channels,
            range_min: d.range_min,
            range_max: d.range_max,
            resolution: d.resolution,
            power_ma: d.power_ma,
            rates: p::RateSupport { min_hz: d.min_rate_hz, max_hz: d.max_rate_hz, discrete_hz: d.discrete_rates_hz },
            current_rate_hz: d.current_rate_hz,
            method: d.method.into(),
            clock: d.clock.into(),
            availability: d.state.into(),
            error: d.error,
            simulated: d.simulated,
        }
    }
}

/// H.264 only: the one codec every supported Android device can encode.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CameraInfo {
    pub id: u32,
    pub name: String,
    pub front_facing: bool,
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    pub bitrate_bps: u32,
    pub hardware_encoder: Option<bool>,
    pub state: SensorState,
    pub simulated: bool,
}

impl From<p::CameraDescriptor> for CameraInfo {
    fn from(c: p::CameraDescriptor) -> Self {
        Self {
            id: c.camera_id,
            name: c.name,
            front_facing: c.front_facing,
            width: c.params.width,
            height: c.params.height,
            fps: c.params.fps,
            bitrate_bps: c.params.bitrate_bps,
            hardware_encoder: c.hardware_encoder,
            state: c.availability.into(),
            simulated: c.simulated,
        }
    }
}

impl From<CameraInfo> for p::CameraDescriptor {
    fn from(c: CameraInfo) -> Self {
        Self {
            camera_id: c.id,
            name: c.name,
            front_facing: c.front_facing,
            params: p::VideoParams { codec: p::VideoCodec::H264, width: c.width, height: c.height, fps: c.fps, bitrate_bps: c.bitrate_bps },
            hardware_encoder: c.hardware_encoder,
            clock: p::ClockDomain::AndroidElapsedRealtime,
            availability: c.state.into(),
            simulated: c.simulated,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Health {
    pub uptime_ns: u64,
    pub cpu_temp_milli_c: Option<i32>,
    pub load_permille: Option<u32>,
    pub mem_available_bytes: Option<u64>,
    pub storage_free_bytes: Option<u64>,
    pub mcu_link_up: Option<bool>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DeviceDetails {
    pub id: String,
    pub name: String,
    pub kind: DeviceType,
    pub software_version: String,
    pub supports_recording: bool,
    pub sensors: Vec<SensorInfo>,
    pub cameras: Vec<CameraInfo>,
    pub health: Option<Health>,
}

impl DeviceDetails {
    pub(crate) fn new(i: p::DeviceInfo, h: Option<p::HealthReport>) -> Self {
        Self {
            id: i.device_id.to_hex(),
            name: i.name,
            kind: i.kind.into(),
            software_version: i.software_version,
            supports_recording: i.supports_local_recording,
            sensors: i.sensors.into_iter().map(Into::into).collect(),
            cameras: i.cameras.into_iter().map(Into::into).collect(),
            health: h.map(|h| Health {
                uptime_ns: h.uptime_ns,
                cpu_temp_milli_c: h.cpu_temp_milli_c,
                load_permille: h.load_permille,
                mem_available_bytes: h.mem_available_bytes,
                storage_free_bytes: h.storage_free_bytes,
                mcu_link_up: h.mcu_link_up,
                warnings: h.warnings,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FoundDevice {
    pub id: String,
    pub name: String,
    pub kind: DeviceType,
    pub host: String,
    pub port: u16,
    pub pairing_open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub paired_at_unix: u64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StreamCounters {
    pub stream: u32,
    pub received: u64,
    pub missing: u64,
    pub duplicates: u64,
}

/// `device = this phone + offset`, true within `uncertainty`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ClockInfo {
    pub offset_ns: i64,
    pub uncertainty_ns: u64,
    pub drift_ppm: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PeerInfo {
    pub id: String,
    pub name: String,
    pub state: LinkState,
    pub detail: Option<String>,
    pub transport: Option<Transport>,
    pub address: Option<String>,
    pub connected_ms: Option<u64>,
    pub rtt_ns: Option<u64>,
    pub latency_ns: Option<u64>,
    pub latency_uncertainty_ns: Option<u64>,
    pub clock: Option<ClockInfo>,
    pub tx_bps: u64,
    pub rx_bps: u64,
    pub loss_permille: u32,
    pub queue_permille: u32,
    pub send_dropped: u64,
    pub rejected_datagrams: u64,
    pub udp: bool,
    pub incoming: Vec<StreamCounters>,
    pub outgoing: Vec<u32>,
    pub recording: Option<RemoteRecording>,
}

impl From<PeerStatus> for PeerInfo {
    fn from(s: PeerStatus) -> Self {
        Self {
            id: s.device.to_hex(),
            name: s.name,
            state: s.state.into(),
            detail: s.detail,
            transport: s.transport.map(Into::into),
            address: s.address,
            connected_ms: s.connected_for.map(|d| d.as_millis() as u64),
            rtt_ns: s.rtt_ns,
            latency_ns: s.latency_ns.map(|l| l.0),
            latency_uncertainty_ns: s.latency_ns.map(|l| l.1),
            clock: s.clock.map(|c| ClockInfo { offset_ns: c.offset_ns, uncertainty_ns: c.uncertainty_ns, drift_ppm: c.drift_ppm }),
            tx_bps: s.tx_bps,
            rx_bps: s.rx_bps,
            loss_permille: s.loss_permille,
            queue_permille: s.queue_fill_permille,
            send_dropped: s.send_dropped,
            rejected_datagrams: s.rejected_datagrams,
            udp: s.datagram_path,
            incoming: s
                .incoming
                .iter()
                .map(|i| StreamCounters { stream: i.stream.0, received: i.received, missing: i.missing, duplicates: i.duplicates })
                .collect(),
            outgoing: s.outgoing.iter().map(|o| o.0).collect(),
            recording: s.recording.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemoteRecording {
    pub state: RemoteRecordState,
    pub session: Option<String>,
    pub bytes: u64,
    pub dropped: u64,
    pub free_bytes: Option<u64>,
    pub error: Option<String>,
}

impl From<p::RemoteRecordingStatus> for RemoteRecording {
    fn from(r: p::RemoteRecordingStatus) -> Self {
        Self {
            state: r.state.into(),
            session: r.session_name,
            bytes: r.bytes_written,
            dropped: r.dropped,
            free_bytes: r.free_bytes,
            error: r.error,
        }
    }
}

/// One stream of one device.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StreamRef {
    pub device: String,
    pub stream: u32,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RecordedStream {
    pub key: StreamRef,
    pub records: u64,
    pub bytes: u64,
    pub dropped: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RecordingStatus {
    pub state: RecordState,
    pub session: Option<String>,
    pub mode: Option<RecordMode>,
    pub elapsed_ms: u64,
    pub bytes: u64,
    pub dropped: u64,
    pub free_bytes: Option<u64>,
    pub queue_permille: u32,
    pub video_suspended: bool,
    pub error: Option<String>,
    pub streams: Vec<RecordedStream>,
}

impl From<rec::RecorderStatus> for RecordingStatus {
    fn from(s: rec::RecorderStatus) -> Self {
        Self {
            state: s.state.into(),
            session: s.session,
            mode: s.selection.map(|x| x.mode.into()),
            elapsed_ms: s.elapsed.as_millis() as u64,
            bytes: s.bytes,
            dropped: s.dropped,
            free_bytes: s.free_bytes,
            queue_permille: s.queue_fill_permille,
            video_suspended: s.video_suspended,
            error: s.error,
            streams: s
                .streams
                .into_iter()
                .map(|x| RecordedStream { key: x.key.into(), records: x.records, bytes: x.bytes, dropped: x.dropped, error: x.error })
                .collect(),
        }
    }
}

impl From<rec::StreamKey> for StreamRef {
    fn from(k: rec::StreamKey) -> Self {
        Self { device: k.device_id.to_hex(), stream: k.stream_id.0 }
    }
}

/// One stream inside a finished recording.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SavedStream {
    pub key: StreamRef,
    pub device_name: String,
    pub title: String,
    /// Null for video.
    pub unit: Option<String>,
    /// A microphone: `load_series` gives its level, `export_wav` the sound.
    pub sound: bool,
    /// From the first to the last record.
    pub duration_ms: u64,
    pub channels: Vec<String>,
    pub simulated: bool,
    pub records: u64,
    pub missing: u64,
    pub dropped: u64,
    pub error: Option<String>,
    /// Absolute paths of the video files; empty for everything else.
    pub video_files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SavedSession {
    pub name: String,
    pub bytes: u64,
    /// `complete`, `recovered`, ... or why the manifest cannot be read.
    pub status: String,
    pub readable: bool,
    pub started_unix_ns: Option<u64>,
    pub ended_unix_ns: Option<u64>,
    pub notes: Vec<String>,
    pub streams: Vec<SavedStream>,
}

impl SavedSession {
    pub(crate) fn new(s: rec::SessionSummary, root: &std::path::Path) -> Self {
        let m = match s.manifest {
            Err(status) => {
                return Self { name: s.name, bytes: s.bytes, status, readable: false, started_unix_ns: None, ended_unix_ns: None, notes: vec![], streams: vec![] }
            }
            Ok(m) => m,
        };
        let dir = root.join(&s.name);
        let stream = |x: rec::StreamRecord| {
            let (title, unit, channels) = match &x.info.media {
                rec::StreamMedia::Sensor(d) => (d.name.clone(), Some(d.unit.clone()), d.channels.clone()),
                rec::StreamMedia::Video(v) => (format!("Camera {}x{}", v.width, v.height), None, vec![]),
            };
            let video = |f: &&rec::manifest::FileRecord| f.path.ends_with(".mp4") && !f.path.split('/').any(|c| c == "..");
            SavedStream {
                key: x.info.key.into(),
                device_name: x.info.device_name.clone(),
                title,
                unit,
                sound: x.info.is_sound(),
                duration_ms: x.last_timestamp_ns.zip(x.first_timestamp_ns).map_or(0, |(b, a)| b.saturating_sub(a) / 1_000_000),
                channels,
                simulated: x.info.simulated,
                records: x.records,
                missing: x.missing,
                dropped: x.dropped,
                error: x.error,
                video_files: x.files.iter().filter(video).map(|f| dir.join(&f.path).to_string_lossy().into_owned()).collect(),
            }
        };
        Self {
            name: s.name,
            bytes: s.bytes,
            status: format!("{:?}", m.status).to_lowercase(),
            readable: true,
            started_unix_ns: Some(m.started_unix_ns),
            ended_unix_ns: m.ended_unix_ns,
            notes: m.notes,
            streams: m.streams.into_iter().map(stream).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VerifyResult {
    pub intact: bool,
    pub files_checked: u32,
    pub records_checked: u64,
    pub problems: Vec<String>,
}

/// One sound file, from one start of a microphone.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WavFile {
    pub path: String,
    pub key: StreamRef,
    /// Frames that are silent only because their sound was lost.
    pub filled_frames: u64,
    pub frames: u64,
    pub rate_hz: u32,
}

/// Samples of one stream, oldest first. `values` holds all channels of the
/// first sample, then of the second, and so on.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SampleBlock {
    pub first_sequence: u64,
    pub timestamps_ns: Vec<u64>,
    pub channels: u32,
    pub values: Vec<f64>,
}

impl SampleBlock {
    pub(crate) fn new(s: &[p::Sample]) -> Self {
        Self {
            first_sequence: s.first().map_or(0, |s| s.sequence),
            timestamps_ns: s.iter().map(|s| s.timestamp_ns).collect(),
            channels: s.first().map_or(0, |s| s.values.len() as u32),
            values: s.iter().flat_map(|s| s.values.to_f64()).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VideoPacket {
    pub device: String,
    pub camera: u32,
    pub sequence: u64,
    pub timestamp_ns: u64,
    pub keyframe: bool,
    /// Frames were lost before this one.
    pub discontinuity: bool,
    pub rotation: u16,
    /// H.264, Annex B. Keyframes start with SPS and PPS.
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum AppEvent {
    DeviceChanged { device: String },
    Connection { device: String, state: LinkState, transport: Option<Transport>, detail: Option<String> },
    Paired { device: String, name: String },
    PairingFailed { attempts_left: u32 },
    StreamOpened { device: String, stream: u32 },
    StreamClosed { device: String, stream: u32, reason: String },
    RequestFailed { device: String, request_id: u32, reason: String, detail: String },
    KeyframeNeeded { camera: u32 },
    VideoBitrate { camera: u32, bps: u32 },
    DatagramPath { device: String, up: bool },
    RemoteRecordingChanged { device: String, status: RemoteRecording },
}

impl From<Event> for AppEvent {
    fn from(e: Event) -> Self {
        let id = |d: DeviceId| d.to_hex();
        match e {
            Event::DeviceChanged(d) => Self::DeviceChanged { device: id(d) },
            Event::Connection { device, state, transport, detail } => {
                Self::Connection { device: id(device), state: state.into(), transport: transport.map(Into::into), detail }
            }
            Event::Paired { device, name } => Self::Paired { device: id(device), name },
            Event::PairingFailed { attempts_left } => Self::PairingFailed { attempts_left },
            Event::StreamOpened { device, stream } => Self::StreamOpened { device: id(device), stream: stream.0 },
            Event::StreamClosed { device, stream, reason } => Self::StreamClosed { device: id(device), stream: stream.0, reason: format!("{reason:?}") },
            Event::RequestFailed { device, request_id, code, detail } => Self::RequestFailed { device: id(device), request_id, reason: format!("{code:?}"), detail },
            Event::KeyframeNeeded { camera_id } => Self::KeyframeNeeded { camera: camera_id },
            Event::VideoBitrate { camera_id, bps } => Self::VideoBitrate { camera: camera_id, bps },
            Event::DatagramPath { device, up } => Self::DatagramPath { device: id(device), up },
            Event::RemoteRecording { device, status } => Self::RemoteRecordingChanged { device: id(device), status: status.into() },
        }
    }
}

#[uniffi::export]
pub fn stream_of_sensor(sensor: u32) -> u32 {
    StreamId::for_sensor(SensorId(sensor)).0
}
#[uniffi::export]
pub fn stream_of_camera(camera: u32) -> u32 {
    StreamId::for_camera(camera).0
}
