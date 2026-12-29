use crate::{device_id_from_public_key, CryptoError};
use sb_protocol::DeviceId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedPeer {
    pub device_id: DeviceId,
    pub public_key: [u8; 32],
    /// User-visible name; local only, freely editable.
    pub name: String,
    pub paired_at_unix: u64,
}

/// Public keys of paired devices. Contains no secrets, but its integrity
/// decides who may connect, so it is written atomically with mode 0600.
#[derive(Debug, Default)]
pub struct TrustStore {
    path: Option<PathBuf>,
    peers: BTreeMap<DeviceId, TrustedPeer>,
}

impl TrustStore {
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn open(path: &Path) -> Result<Self, CryptoError> {
        let peers: Vec<TrustedPeer> = match std::fs::read(path) {
            Ok(b) => serde_json::from_slice(&b).map_err(std::io::Error::other)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(e.into()),
        };
        if peers.iter().any(|p| device_id_from_public_key(&p.public_key) != p.device_id) {
            return Err(std::io::Error::other("trust store entry does not match its key").into());
        }
        Ok(Self { path: Some(path.to_owned()), peers: peers.into_iter().map(|p| (p.device_id, p)).collect() })
    }

    pub fn get(&self, id: &DeviceId) -> Option<&TrustedPeer> {
        self.peers.get(id)
    }
    pub fn is_trusted(&self, public_key: &[u8; 32]) -> bool {
        self.peers.get(&device_id_from_public_key(public_key)).is_some_and(|p| p.public_key == *public_key)
    }
    pub fn iter(&self) -> impl Iterator<Item = &TrustedPeer> {
        self.peers.values()
    }

    pub fn add(&mut self, public_key: [u8; 32], name: &str, paired_at_unix: u64) -> Result<DeviceId, CryptoError> {
        let device_id = device_id_from_public_key(&public_key);
        self.mutate(|p| {
            p.insert(device_id, TrustedPeer { device_id, public_key, name: name.to_owned(), paired_at_unix });
        })?;
        Ok(device_id)
    }
    pub fn rename(&mut self, id: &DeviceId, name: &str) -> Result<bool, CryptoError> {
        let known = self.peers.contains_key(id);
        self.mutate(|p| {
            if let Some(p) = p.get_mut(id) {
                p.name = name.to_owned();
            }
        })?;
        Ok(known)
    }
    pub fn remove(&mut self, id: &DeviceId) -> Result<bool, CryptoError> {
        let known = self.peers.contains_key(id);
        self.mutate(|p| {
            p.remove(id);
        })?;
        Ok(known)
    }

    /// Persist first, then commit in memory, so both always agree.
    fn mutate(&mut self, f: impl FnOnce(&mut BTreeMap<DeviceId, TrustedPeer>)) -> Result<(), CryptoError> {
        let mut next = self.peers.clone();
        f(&mut next);
        if let Some(path) = &self.path {
            let list: Vec<_> = next.values().collect();
            write_private(path, &serde_json::to_vec_pretty(&list).map_err(std::io::Error::other)?)?;
        }
        self.peers = next;
        Ok(())
    }
}

/// Atomically replace `path` with a file only the owner can read.
pub(crate) fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}
