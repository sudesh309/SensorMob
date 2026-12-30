use crate::{select::StreamInfo, RecorderConfig, RecorderError, Selection};
use sb_protocol::{ClockDomain, DeviceId};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;

pub const MANIFEST: &str = "manifest.json";
pub const SUMS: &str = "checksums/SHA256SUMS";
pub const MARKER: &str = "recovery/in_progress";
/// 2 since recordings can contain sound. Version 1 is still read.
pub const MANIFEST_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    /// Being written, or the writer died before finalizing.
    Recording,
    Complete,
    /// Cleanly finalized early because storage ran low.
    StoppedStorageLow,
    /// Finalized, but at least one stream hit a write error.
    CompleteWithErrors,
    /// Reconstructed after an interruption.
    Recovered,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileRecord {
    /// Relative to the session directory, `/`-separated.
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamRecord {
    pub info: StreamInfo,
    /// `sbr` (samples) or `mp4`.
    pub format: String,
    pub format_version: u32,
    pub files: Vec<FileRecord>,
    /// Samples, frames or sound blocks actually written.
    pub records: u64,
    pub first_sequence: Option<u64>,
    pub last_sequence: Option<u64>,
    pub first_timestamp_ns: Option<u64>,
    pub last_timestamp_ns: Option<u64>,
    /// Sequence numbers that never reached the recorder (network loss).
    pub missing: u64,
    /// Offered to the recorder but lost to a full queue, storage policy or
    /// write error. Non-zero means the recording is incomplete.
    pub dropped: u64,
    /// Frames before the first keyframe; undecodable, hence not written.
    pub skipped_before_keyframe: u64,
    pub error: Option<String>,
}

/// Links a device clock to the recorder's clock at one instant:
/// `device_time = recorder_time + offset_ns`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClockRecord {
    pub device_id: DeviceId,
    pub domain: ClockDomain,
    pub offset_ns: i64,
    pub uncertainty_ns: u64,
    pub drift_ppm: Option<f64>,
    pub measured_at_ns: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub version: u32,
    pub session: String,
    pub status: SessionStatus,
    pub recorder_device: DeviceId,
    pub software_version: String,
    pub selection: Selection,
    pub config: RecorderConfig,
    pub started_unix_ns: u64,
    pub ended_unix_ns: Option<u64>,
    /// Recorder monotonic clock at `started_unix_ns`.
    pub started_monotonic_ns: u64,
    pub clocks: Vec<ClockRecord>,
    pub streams: Vec<StreamRecord>,
    pub notes: Vec<String>,
}

impl Manifest {
    pub fn load(session: &Path) -> Result<Self, RecorderError> {
        let m: Self = serde_json::from_slice(&std::fs::read(session.join(MANIFEST))?)?;
        if m.format != "sensbridge-session" || !(1..=MANIFEST_VERSION).contains(&m.version) {
            return Err(RecorderError::Corrupt("unsupported manifest version"));
        }
        Ok(m)
    }

    /// Atomic replace: a reader sees the old or the new manifest, never half.
    pub fn store(&self, session: &Path) -> Result<Vec<u8>, RecorderError> {
        let data = serde_json::to_vec_pretty(self)?;
        write_atomic(&session.join(MANIFEST), &data)?;
        Ok(data)
    }
}

pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    if let Some(d) = path.parent() {
        std::fs::File::open(d)?.sync_all()?;
    }
    Ok(())
}
