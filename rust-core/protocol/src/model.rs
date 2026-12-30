//! Device, sensor and camera descriptions exchanged between peers.

use crate::{DeviceId, ProtocolError, SensorId, MAX_SOUND_CHANNELS, MAX_SOUND_RATE, MIN_SOUND_RATE};
use serde::{Deserialize, Serialize};

pub const MAX_NAME: usize = 128;
pub const MAX_SENSORS: usize = 512;
pub const MAX_CAMERAS: usize = 16;
pub const MAX_CHANNELS: usize = 32;
pub const MAX_RATES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeviceKind {
    Android,
    RaspberryPi,
    ArduinoUnoQ,
    GenericLinux,
    /// Test peer; everything it reports is simulated.
    Simulator,
}

impl DeviceKind {
    /// Directory name used in recordings.
    pub fn dir_name(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::RaspberryPi => "raspberry_pi",
            Self::ArduinoUnoQ => "arduino_uno_q",
            Self::GenericLinux => "generic_linux",
            Self::Simulator => "simulator",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SensorKind {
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
    Other(String),
    /// Since version 2.
    Microphone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DataType {
    F32,
    F64,
    I32,
    I64,
    /// Sound, sent as [`crate::SoundBlock`]s and never as single samples.
    /// Since version 2.
    I16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Availability {
    /// Present and can be activated.
    Available,
    /// Currently producing data.
    Active,
    /// Present, deliberately switched off.
    Inactive,
    /// The hardware or platform does not offer it.
    Unsupported,
    TemporarilyUnavailable,
    Faulted,
}

impl Availability {
    /// Legal state changes. `Unsupported` is terminal for one registration.
    pub fn can_become(self, next: Self) -> bool {
        use Availability::*;
        self == next
            || match self {
                Unsupported => false,
                Faulted | TemporarilyUnavailable => next != Unsupported || self == Faulted,
                Available | Inactive | Active => true,
            }
    }
}

/// Which clock produced a timestamp. Timestamps are only comparable within
/// one domain of one device; `ClockRelation` links domains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ClockDomain {
    /// `SystemClock.elapsedRealtimeNanos()`.
    AndroidElapsedRealtime,
    /// `CLOCK_BOOTTIME`.
    LinuxBoottime,
    /// Microcontroller uptime counter.
    McuUptime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AcquisitionMethod {
    AndroidSensorManager,
    AndroidLocation,
    LinuxGpio,
    LinuxI2c,
    LinuxSpi,
    LinuxUart,
    LinuxIio,
    LinuxHwmon,
    ExternalAdc,
    McuAdc,
    McuGpio,
    McuI2c,
    McuSpi,
    /// Supplied by an external process over the JSONL socket.
    ExternalProducer,
    Simulated,
    /// Since version 2.
    AndroidAudioRecord,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RateSupport {
    pub min_hz: Option<f64>,
    pub max_hz: Option<f64>,
    /// Non-empty when only specific rates are possible.
    pub discrete_hz: Vec<f64>,
}

impl RateSupport {
    pub fn range(min: f64, max: f64) -> Self {
        Self { min_hz: Some(min), max_hz: Some(max), discrete_hz: vec![] }
    }

    /// Nearest rate the sensor supports.
    pub fn clamp(&self, hz: f64) -> f64 {
        if let Some(best) =
            self.discrete_hz.iter().copied().min_by(|a, b| (a - hz).abs().total_cmp(&(b - hz).abs()))
        {
            return best;
        }
        let hz = self.max_hz.map_or(hz, |m| hz.min(m));
        self.min_hz.map_or(hz, |m| hz.max(m))
    }
}

/// `None` means "the platform does not report this", never a guess.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensorDescriptor {
    pub sensor_id: SensorId,
    pub kind: SensorKind,
    pub name: String,
    pub vendor: Option<String>,
    pub version: Option<u32>,
    pub unit: String,
    pub data_type: DataType,
    /// One label per value, e.g. `["x", "y", "z"]`.
    pub channels: Vec<String>,
    pub range_min: Option<f64>,
    pub range_max: Option<f64>,
    pub resolution: Option<f64>,
    pub power_ma: Option<f64>,
    pub rates: RateSupport,
    pub current_rate_hz: Option<f64>,
    pub method: AcquisitionMethod,
    pub clock: ClockDomain,
    pub availability: Availability,
    pub error: Option<String>,
    /// True for test sources. Must never be false for generated data.
    pub simulated: bool,
}

impl SensorDescriptor {
    /// Whether it delivers [`crate::SoundBlock`]s instead of samples.
    pub fn is_sound(&self) -> bool {
        self.data_type == DataType::I16
    }

    /// Lowest protocol version that can describe this sensor. Older peers must
    /// not be told about it: they could not read the message.
    pub fn min_version(&self) -> u8 {
        let new = self.is_sound() || self.kind == SensorKind::Microphone || self.method == AcquisitionMethod::AndroidAudioRecord;
        if new { 2 } else { 1 }
    }

    pub fn validate(&self) -> Result<(), ProtocolError> {
        let bad = |s: &'static str| Err(ProtocolError::Invalid(s));
        let long = |s: &str| s.len() > MAX_NAME;
        if self.sensor_id.0 == 0 || self.sensor_id.0 >= crate::CAMERA_STREAM_BASE {
            return bad("sensor id out of range");
        }
        if self.name.is_empty() || long(&self.name) || long(&self.unit) {
            return bad("sensor name or unit length");
        }
        if self.vendor.as_deref().is_some_and(long) {
            return bad("vendor length");
        }
        if matches!(&self.kind, SensorKind::Other(k) if k.is_empty() || long(k)) {
            return bad("sensor kind length");
        }
        if self.error.as_ref().is_some_and(|e| e.len() > 1024) {
            return bad("error text length");
        }
        if self.channels.is_empty() || self.channels.len() > MAX_CHANNELS || self.channels.iter().any(|c| long(c)) {
            return bad("channel list");
        }
        let floats = [self.range_min, self.range_max, self.resolution, self.power_ma, self.current_rate_hz];
        if floats.iter().flatten().any(|v| !v.is_finite()) {
            return bad("non-finite metadata");
        }
        if matches!((self.range_min, self.range_max), (Some(a), Some(b)) if a > b) {
            return bad("range");
        }
        let r = &self.rates;
        if r.discrete_hz.len() > MAX_RATES
            || r.min_hz.iter().chain(&r.max_hz).chain(&r.discrete_hz).any(|v| !v.is_finite() || *v < 0.0)
            || matches!((r.min_hz, r.max_hz), (Some(a), Some(b)) if a > b)
        {
            return bad("rates");
        }
        if self.simulated != (self.method == AcquisitionMethod::Simulated) {
            return bad("simulated flag must match acquisition method");
        }
        if self.is_sound() {
            let possible = |hz: &f64| hz.fract() == 0.0 && (MIN_SOUND_RATE as f64..=MAX_SOUND_RATE as f64).contains(hz);
            if self.channels.len() > MAX_SOUND_CHANNELS || r.discrete_hz.is_empty() || !r.discrete_hz.iter().all(possible) {
                return bad("sound format");
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum VideoCodec {
    H264 = 0,
    Mjpeg = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoParams {
    pub codec: VideoCodec,
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    pub bitrate_bps: u32,
}

impl VideoParams {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.width == 0 || self.height == 0 || self.width > 8192 || self.height > 8192 {
            return Err(ProtocolError::Invalid("video size"));
        }
        if self.fps == 0 || self.fps > 240 || self.bitrate_bps == 0 {
            return Err(ProtocolError::Invalid("video rate"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraDescriptor {
    pub camera_id: u32,
    pub name: String,
    pub front_facing: bool,
    pub params: VideoParams,
    pub hardware_encoder: Option<bool>,
    pub clock: ClockDomain,
    pub availability: Availability,
    pub simulated: bool,
}

impl CameraDescriptor {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.camera_id >= crate::CAMERA_STREAM_BASE || self.name.is_empty() || self.name.len() > MAX_NAME {
            return Err(ProtocolError::Invalid("camera descriptor"));
        }
        self.params.validate()
    }
}

/// Full capability snapshot of one device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub device_id: DeviceId,
    pub name: String,
    pub kind: DeviceKind,
    pub software_version: String,
    /// Random per process start. Sequence numbers restart when it changes.
    pub instance_id: u64,
    /// Increases with every capability change.
    pub capability_version: u64,
    pub supports_local_recording: bool,
    pub sensors: Vec<SensorDescriptor>,
    pub cameras: Vec<CameraDescriptor>,
}

impl DeviceInfo {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.name.is_empty() || self.name.len() > MAX_NAME || self.software_version.len() > MAX_NAME {
            return Err(ProtocolError::Invalid("device name"));
        }
        if self.sensors.len() > MAX_SENSORS || self.cameras.len() > MAX_CAMERAS {
            return Err(ProtocolError::Invalid("too many capabilities"));
        }
        let mut ids = std::collections::HashSet::new();
        for s in &self.sensors {
            s.validate()?;
            if !ids.insert(s.sensor_id) {
                return Err(ProtocolError::Invalid("duplicate sensor id"));
            }
        }
        self.cameras.iter().try_for_each(CameraDescriptor::validate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rate_clamping() {
        assert_eq!(RateSupport::range(1.0, 100.0).clamp(400.0), 100.0);
        assert_eq!(RateSupport::range(1.0, 100.0).clamp(0.1), 1.0);
        let d = RateSupport { discrete_hz: vec![10.0, 50.0, 200.0], ..Default::default() };
        assert_eq!(d.clamp(60.0), 50.0);
        assert_eq!(RateSupport::default().clamp(7.0), 7.0);
    }
    #[test]
    fn availability_transitions() {
        use Availability::*;
        assert!(Available.can_become(Active));
        assert!(Faulted.can_become(Available));
        assert!(!Unsupported.can_become(Active));
        assert!(!TemporarilyUnavailable.can_become(Unsupported));
    }
}
