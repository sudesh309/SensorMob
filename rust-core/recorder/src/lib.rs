//! Recording subsystem.
//!
//! Fully decoupled from the network: callers *offer* data, which is either
//! ignored (recording off or stream not selected) or copied into the
//! recorder's own bounded queue. `offer_*` never blocks and never touches disk;
//! a dedicated writer thread does all I/O. A failing disk can therefore end a
//! recording but never acquisition or streaming.
//!
//! On-disk layout and formats: `docs/RECORDING_FORMAT.md`.

pub mod container;
pub mod fmp4;
pub mod manifest;
mod export;
mod recorder;
mod select;
mod session;
mod storage;
mod verify;

pub use export::{export_csv, export_wav, level_db, load_series, wav_header, WavFile};
pub use manifest::{Manifest, SessionStatus, StreamRecord};
pub use recorder::{Offer, Recorder, RecorderConfig, RecorderState, RecorderStatus, StreamStatus};
pub use select::{Mode, Origin, Selection, StreamInfo, StreamKey, StreamMedia};
pub use storage::{DiskProbe, StoragePolicy, StorageProbe};
pub use verify::{delete_session, list_sessions, recover_sessions, verify_session, FileProblem, SessionSummary, VerifyReport};

#[derive(Debug, thiserror::Error)]
pub enum RecorderError {
    #[error("a recording is already running")]
    AlreadyRecording,
    #[error("no recording is running")]
    NotRecording,
    #[error("not enough free storage: {free} bytes free, {required} required")]
    StorageLow { free: u64, required: u64 },
    #[error("invalid session name")]
    InvalidSession,
    #[error("session is still being written")]
    InUse,
    #[error("corrupt recording: {0}")]
    Corrupt(&'static str),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("manifest: {0}")]
    Json(#[from] serde_json::Error),
}
