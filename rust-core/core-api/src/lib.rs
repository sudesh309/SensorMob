//! The SensBridge node: everything a device needs except platform APIs.
//!
//! A [`Node`] owns identity, trust, sessions, stream routing and the recorder.
//! Platform code feeds it samples and encoded frames and implements
//! [`NodeHandler`] to receive data and to switch sensors on and off.
//!
//! Three independent switches, never coupled implicitly:
//! acquisition ([`Node::enable_sensor`]), streaming ([`Node::subscribe`],
//! [`Node::push_stream`]) and recording ([`Node::recorder`]).

mod connect;
mod node;
mod session;
mod udp;

pub use node::{Node, PeerStatus, StreamStats};
pub use sb_crypto::{Identity, PairingCode, TrustStore, TrustedPeer};
pub use sb_registry::ConnectionState;
pub use sb_transport::TransportKind;

use sb_protocol::*;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error(transparent)]
    Crypto(#[from] sb_crypto::CryptoError),
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error(transparent)]
    Registry(#[from] sb_registry::RegistryError),
    #[error(transparent)]
    Recorder(#[from] sb_recorder::RecorderError),
    #[error("link: {0}")]
    Io(#[from] std::io::Error),
    /// The peer hung up during the handshake, which is all it says on failure.
    #[error("the device ended the connection: the code is wrong or has expired, or the devices are no longer paired")]
    Refused,
    #[error("device {0} is not paired")]
    NotPaired(DeviceId),
    #[error("device {0} is not connected")]
    NotConnected(DeviceId),
    #[error("expected device {expected}, but {found} answered")]
    WrongDevice { expected: DeviceId, found: DeviceId },
    #[error("sensor control: {0}")]
    Controller(String),
    #[error("{0}")]
    Invalid(&'static str),
    #[error("node is shutting down")]
    ShuttingDown,
}

/// How telemetry travels when both paths are available.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelemetryQos {
    /// Over the ordered link: no loss while connected, possible delay spikes.
    Reliable,
    /// Over UDP when available: lowest latency, losses are counted.
    LowLatency,
}

#[derive(Debug, Clone)]
pub struct Tuning {
    pub telemetry_qos: TelemetryQos,
    /// Longest time a sample waits for others to share its packet.
    pub batch_window: Duration,
    /// A link without any valid record for this long is dead.
    pub link_timeout: Duration,
    pub handshake_timeout: Duration,
    /// Force a fresh key agreement after this long.
    pub session_lifetime: Duration,
    pub reconnect_min: Duration,
    pub reconnect_max: Duration,
    /// Keep sensors running this long for a subscriber that lost its link.
    pub demand_grace: Duration,
    /// While on a fallback link, retry better ones this often.
    pub upgrade_interval: Duration,
    /// Unauthenticated connection attempts per source: burst and per second.
    pub handshake_burst: u32,
    pub handshake_per_second: f64,
    /// Highest protocol version offered when connecting. Lower it only to
    /// behave like older software.
    pub max_protocol: u8,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            telemetry_qos: TelemetryQos::Reliable,
            batch_window: Duration::from_millis(10),
            link_timeout: Duration::from_secs(6),
            handshake_timeout: Duration::from_secs(10),
            session_lifetime: Duration::from_secs(12 * 3600),
            reconnect_min: Duration::from_millis(250),
            reconnect_max: Duration::from_secs(15),
            demand_grace: Duration::from_secs(30),
            upgrade_interval: Duration::from_secs(20),
            handshake_burst: 10,
            handshake_per_second: 0.5,
            max_protocol: PROTOCOL_MAX,
        }
    }
}

/// What paired peers may ask of this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PeerPermissions {
    /// Subscribe to sensors (and thereby activate them).
    pub subscribe: bool,
    pub configure_sensors: bool,
    pub control_recording: bool,
}

pub struct NodeConfig {
    pub name: String,
    pub kind: DeviceKind,
    pub software_version: String,
    pub identity: Identity,
    pub trust: TrustStore,
    pub recordings_dir: PathBuf,
    pub recorder: sb_recorder::RecorderConfig,
    pub storage: std::sync::Arc<dyn sb_recorder::StorageProbe>,
    pub permissions: PeerPermissions,
    pub clock: ClockDomain,
    pub tuning: Tuning,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Capabilities, health or name of a remote device changed.
    DeviceChanged(DeviceId),
    Connection { device: DeviceId, state: ConnectionState, transport: Option<TransportKind>, detail: Option<String> },
    Paired { device: DeviceId, name: String },
    PairingFailed { attempts_left: u32 },
    StreamOpened { device: DeviceId, stream: StreamId },
    StreamClosed { device: DeviceId, stream: StreamId, reason: CloseReason },
    RequestFailed { device: DeviceId, request_id: u32, code: ErrorCode, detail: String },
    /// The encoder of this camera should emit a keyframe soon.
    KeyframeNeeded { camera_id: u32 },
    /// Network capacity changed; suggested encoder bitrate.
    VideoBitrate { camera_id: u32, bps: u32 },
    /// Whether media can use UDP to this peer.
    DatagramPath { device: DeviceId, up: bool },
    RemoteRecording { device: DeviceId, status: RemoteRecordingStatus },
}

pub struct IncomingFrame<'a> {
    pub from: DeviceId,
    pub stream: StreamId,
    pub sequence: u64,
    pub timestamp_ns: u64,
    pub keyframe: bool,
    pub codec_config: bool,
    /// Frames were lost before this one; the decoder may show artifacts
    /// until the next keyframe.
    pub discontinuity: bool,
    pub frame: &'a VideoFrame,
}

/// A sound block as it arrives from a peer.
pub struct IncomingSound<'a> {
    pub from: DeviceId,
    pub stream: StreamId,
    pub sequence: u64,
    /// Acquisition time of the first frame in the source's clock.
    pub timestamp_ns: u64,
    /// Newer blocks were already delivered.
    pub late: bool,
    pub block: &'a SoundBlock,
}

/// Callbacks run on node threads and must return quickly.
pub trait NodeHandler: Send + Sync {
    fn on_event(&self, _event: Event) {}
    fn on_samples(&self, _from: DeviceId, _stream: StreamId, _batch: &SampleBatch) {}
    fn on_frame(&self, _frame: IncomingFrame<'_>) {}
    fn on_sound(&self, _sound: IncomingSound<'_>) {}

    /// Start (`Some(rate)`), re-rate, or stop (`None`) a local sensor. Returns
    /// the rate actually configured, or 0 for event-driven sources without one.
    /// Called only when effective demand changes.
    fn set_sensor_demand(&self, _sensor: SensorId, _rate_hz: Option<f64>) -> Result<f64, String> {
        Err("sensor control is not supported".into())
    }
}

/// `CLOCK_BOOTTIME`: monotonic, counts suspend, and on Android identical to
/// `SystemClock.elapsedRealtimeNanos()`, the clock of sensor events.
pub fn now_ns() -> u64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

pub(crate) fn unix_seconds() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Lock helper: a panicked handler thread must not poison the whole node.
pub(crate) fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
