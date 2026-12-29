//! Control-plane messages. Always sent on the reliable channel.
//!
//! Enum variants are append-only: postcard identifies them by position.

use crate::{
    model::*, ClockDomain, ProtocolError, SensorId, StreamId, MAX_CONTROL_PAYLOAD,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorCode {
    UnknownSensor,
    UnknownStream,
    Unavailable,
    Unsupported,
    InvalidRequest,
    Busy,
    StorageUnavailable,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StreamSpec {
    Sensor { sensor_id: SensorId, rate_hz: f64 },
    Video { camera_id: u32, params: VideoParams },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CloseReason {
    Requested,
    SensorGone,
    Fault,
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ByeReason {
    UserRequest,
    Shutdown,
    SessionExpired,
    Unpaired,
    ProtocolError,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordingCommand {
    /// Empty list = every stream the device acquires locally.
    Start { streams: Vec<StreamId> },
    Stop,
    Restart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RecordingState {
    #[default]
    Off,
    Recording,
    Finalizing,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RemoteRecordingStatus {
    pub state: RecordingState,
    pub session_name: Option<String>,
    /// Streams actually written to the device's own storage.
    pub streams: Vec<StreamId>,
    pub bytes_written: u64,
    pub dropped: u64,
    pub free_bytes: Option<u64>,
    pub error: Option<String>,
}

/// Receiver-side statistics for one stream over the last report interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamReport {
    pub stream_id: StreamId,
    pub received: u64,
    pub missing: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HealthReport {
    pub uptime_ns: u64,
    pub cpu_temp_milli_c: Option<i32>,
    pub load_permille: Option<u32>,
    pub mem_available_bytes: Option<u64>,
    pub storage_free_bytes: Option<u64>,
    /// UNO Q only: whether the microcontroller link is alive.
    pub mcu_link_up: Option<bool>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Control {
    /// First message in both directions after the handshake.
    Capabilities(DeviceInfo),
    SensorUpsert { capability_version: u64, sensor: SensorDescriptor },
    SensorRemoved { capability_version: u64, sensor_id: SensorId },
    CameraUpsert { capability_version: u64, camera: CameraDescriptor },
    CameraRemoved { capability_version: u64, camera_id: u32 },

    /// Ask the peer to start sending one of its streams.
    Subscribe { request_id: u32, spec: StreamSpec },
    Unsubscribe { request_id: u32, stream_id: StreamId },
    /// Sender announces a stream before its first data message.
    StreamOpen { stream_id: StreamId, spec: StreamSpec, clock: ClockDomain, simulated: bool },
    StreamClose { stream_id: StreamId, reason: CloseReason },
    ConfigureSensor { request_id: u32, sensor_id: SensorId, enabled: bool, rate_hz: Option<f64> },
    Ack { request_id: u32 },
    Nack { request_id: u32, code: ErrorCode, detail: String },

    TimeRequest { t1: u64 },
    TimeResponse { t1: u64, t2: u64, t3: u64 },
    /// `domain_time + offset_ns = device_time`, for secondary clocks (MCU).
    ClockRelation { domain: ClockDomain, offset_ns: i64, uncertainty_ns: u64 },

    /// UDP port on which this side accepts protected datagrams.
    DatagramOffer { port: u16 },
    /// Datagrams from the peer have been authenticated; media may use UDP.
    DatagramConfirmed,
    /// Carried over UDP to open the path and learn the peer's address.
    DatagramProbe,

    StreamReports(Vec<StreamReport>),
    KeyframeRequest { stream_id: StreamId },

    Recording { request_id: u32, command: RecordingCommand },
    RecordingStatus(RemoteRecordingStatus),
    Health(HealthReport),
    Bye { reason: ByeReason },
}

impl Control {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let v = postcard::to_allocvec(self).map_err(|_| ProtocolError::Control)?;
        if v.len() > MAX_CONTROL_PAYLOAD {
            return Err(ProtocolError::TooLarge { len: v.len(), max: MAX_CONTROL_PAYLOAD });
        }
        Ok(v)
    }

    /// Decode and validate. Input is authenticated but still untrusted.
    pub fn decode(b: &[u8]) -> Result<Self, ProtocolError> {
        if b.len() > MAX_CONTROL_PAYLOAD {
            return Err(ProtocolError::TooLarge { len: b.len(), max: MAX_CONTROL_PAYLOAD });
        }
        let (c, rest) = postcard::take_from_bytes::<Self>(b).map_err(|_| ProtocolError::Control)?;
        if !rest.is_empty() {
            return Err(ProtocolError::TrailingBytes { extra: rest.len() });
        }
        c.validate()?;
        Ok(c)
    }

    fn validate(&self) -> Result<(), ProtocolError> {
        let spec_ok = |s: &StreamSpec| match s {
            StreamSpec::Sensor { rate_hz, .. } if !rate_hz.is_finite() || *rate_hz <= 0.0 => {
                Err(ProtocolError::Invalid("sampling rate"))
            }
            StreamSpec::Video { params, .. } => params.validate(),
            _ => Ok(()),
        };
        match self {
            Self::Capabilities(d) => d.validate(),
            Self::SensorUpsert { sensor, .. } => sensor.validate(),
            Self::CameraUpsert { camera, .. } => camera.validate(),
            Self::Subscribe { spec, .. } | Self::StreamOpen { spec, .. } => spec_ok(spec),
            Self::ConfigureSensor { rate_hz: Some(r), .. } if !r.is_finite() || *r <= 0.0 => {
                Err(ProtocolError::Invalid("sampling rate"))
            }
            Self::Nack { detail, .. } if detail.len() > 1024 => Err(ProtocolError::Invalid("detail length")),
            _ => Ok(()),
        }
    }
}
