use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

/// Free-space source; replaceable so storage exhaustion can be tested.
pub trait StorageProbe: Send + Sync {
    fn free_bytes(&self, path: &Path) -> io::Result<u64>;
}

pub struct DiskProbe;

impl StorageProbe for DiskProbe {
    fn free_bytes(&self, path: &Path) -> io::Result<u64> {
        let s = rustix::fs::statvfs(path)?;
        Ok(s.f_bavail.saturating_mul(s.f_frsize))
    }
}

/// What to do when free space falls below the reserve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoragePolicy {
    /// Finalize the session cleanly and report the reason.
    Stop,
    /// Stop recording video at the reserve, everything at half the reserve.
    DropVideoFirst,
}
