use sb_protocol::{ClockDomain, DeviceId, DeviceKind, SensorDescriptor, StreamId, VideoParams};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct StreamKey {
    pub device_id: DeviceId,
    pub stream_id: StreamId,
}

/// Where a stream comes from, relative to the recording device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Acquired by this device (uplink when this device is the phone).
    Local,
    /// Received from a peer (downlink when this device is the phone).
    Remote,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamMedia {
    Sensor(Box<SensorDescriptor>),
    Video(VideoParams),
}

/// Metadata of a recordable stream. Holds no payload, so it may be registered
/// while recording is off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamInfo {
    pub key: StreamKey,
    pub device_name: String,
    pub device_kind: DeviceKind,
    pub origin: Origin,
    pub media: StreamMedia,
    pub clock: ClockDomain,
    pub simulated: bool,
    /// Producer process instance; sequence numbers restart when it changes.
    pub instance_id: u64,
}

impl StreamInfo {
    pub fn is_video(&self) -> bool {
        matches!(self.media, StreamMedia::Video(_))
    }
    pub fn is_sound(&self) -> bool {
        matches!(&self.media, StreamMedia::Sensor(d) if d.is_sound())
    }
    /// Version of this stream's `.sbr` file.
    pub(crate) fn container_version(&self) -> u8 {
        if self.is_sound() { crate::container::SOUND_VERSION } else { crate::container::VERSION }
    }
}

/// Recording modes. "Off" is the absence of a session, not a mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Streams acquired by this device.
    Uplink,
    /// Streams received from peers.
    Downlink,
    /// Uplink and downlink.
    Bidirectional,
    SensorOnly,
    CameraOnly,
    /// Every stream of every kind.
    Full,
    /// Only what [`Selection`] names explicitly.
    Selected,
}

/// For `Mode::Selected`: the union of both sets. For every other mode:
/// optional narrowing; an empty set does not narrow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub mode: Mode,
    pub devices: BTreeSet<DeviceId>,
    pub streams: BTreeSet<StreamKey>,
}

impl Selection {
    pub fn mode(mode: Mode) -> Self {
        Self { mode, devices: BTreeSet::new(), streams: BTreeSet::new() }
    }

    pub fn includes(&self, s: &StreamInfo) -> bool {
        let named = self.devices.contains(&s.key.device_id) || self.streams.contains(&s.key);
        let by_mode = match self.mode {
            Mode::Selected => return named,
            Mode::Uplink => s.origin == Origin::Local,
            Mode::Downlink => s.origin == Origin::Remote,
            Mode::Bidirectional | Mode::Full => true,
            Mode::SensorOnly => !s.is_video(),
            Mode::CameraOnly => s.is_video(),
        };
        by_mode && (named || (self.devices.is_empty() && self.streams.is_empty()))
    }
}
