//! Hands incoming video and sound to local programs, e.g.
//! `ffplay -f h264 unix:/run/sensbridge/video-1a2b3c4d-0.sock` or
//! `ffplay unix:/run/sensbridge/sound-1a2b3c4d-2114977792.sock`, which is a WAV
//! file that does not end.

use crate::guard;
use sb_protocol::{DeviceId, SoundBlock, StreamId, CAMERA_STREAM_BASE};
use sb_recorder::wav_header;
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_VIEWERS: usize = 4;
/// Video frames or sound blocks: one to two seconds.
const QUEUE: usize = 60;

struct Viewer {
    tx: SyncSender<Arc<[u8]>>,
    /// Video: decoding can only start, or resume after a drop, at a keyframe.
    /// Sound: the header was sent.
    synced: bool,
}

struct Output {
    path: PathBuf,
    viewers: Arc<Mutex<Vec<Viewer>>>,
    /// Sound: rate and channels that the viewers were told.
    format: (u32, u8),
}

impl Drop for Output {
    fn drop(&mut self) {
        // The accept thread ends once it is the only owner of `viewers`.
        let _ = std::os::unix::net::UnixStream::connect(&self.path);
        let _ = std::fs::remove_file(&self.path);
    }
}

pub(crate) struct MediaOut {
    dir: PathBuf,
    /// `None` when the socket could not be created; not retried per frame.
    outputs: Mutex<HashMap<(DeviceId, StreamId), Option<Output>>>,
}

impl MediaOut {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, outputs: Mutex::default() }
    }

    pub fn close(&self, d: DeviceId, s: StreamId) {
        guard(&self.outputs).remove(&(d, s));
    }

    pub fn frame(&self, d: DeviceId, s: StreamId, keyframe: bool, data: &[u8]) {
        let mut all = guard(&self.outputs);
        let out = all.entry((d, s)).or_insert_with(|| {
            let p = self.dir.join(format!("video-{}-{}.sock", d.short(), s.0 & !CAMERA_STREAM_BASE));
            Output::open(p).inspect_err(|e| log::warn!("no local video output: {e}")).ok()
        });
        let Some(out) = out else { return };
        let mut v = guard(&out.viewers);
        if v.is_empty() {
            return;
        }
        let data: Arc<[u8]> = data.into();
        v.retain_mut(|v| {
            v.synced |= keyframe;
            if !v.synced {
                return true;
            }
            match v.tx.try_send(data.clone()) {
                Ok(()) => true,
                Err(TrySendError::Full(_)) => {
                    v.synced = false;
                    true
                }
                Err(TrySendError::Disconnected(_)) => false,
            }
        });
    }
}

impl MediaOut {
    /// Lost blocks are left out. A program that is too slow is disconnected, so
    /// that it notices; so is every program when the format changes.
    pub fn sound(&self, d: DeviceId, s: StreamId, b: &SoundBlock) {
        let mut all = guard(&self.outputs);
        let out = all.entry((d, s)).or_insert_with(|| {
            let p = self.dir.join(format!("sound-{}-{s}.sock", d.short()));
            Output::open(p).inspect_err(|e| log::warn!("no local sound output: {e}")).ok()
        });
        let Some(out) = out else { return };
        let mut v = guard(&out.viewers);
        let format = (b.rate_hz, b.channels);
        if out.format != format {
            out.format = format;
            v.retain(|v| !v.synced);
        }
        if v.is_empty() {
            return;
        }
        let data: Arc<[u8]> = b.pcm.iter().flat_map(|x| x.to_le_bytes()).collect();
        v.retain_mut(|v| {
            if !std::mem::replace(&mut v.synced, true) && v.tx.try_send(wav_header(format.0, format.1, u32::MAX).as_slice().into()).is_err() {
                return false;
            }
            v.tx.try_send(data.clone()).is_ok()
        });
    }
}

impl Output {
    fn open(path: PathBuf) -> std::io::Result<Self> {
        let _ = std::fs::remove_file(&path);
        let l = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o660))?;
        let viewers = Arc::new(Mutex::new(Vec::<Viewer>::new()));
        let v = Arc::downgrade(&viewers);
        std::thread::Builder::new().name("media-out".into()).spawn(move || {
            for c in l.incoming().flatten() {
                let Some(v) = v.upgrade() else { return };
                let _ = c.set_write_timeout(Some(Duration::from_secs(5)));
                let mut v = guard(&v);
                if v.len() >= MAX_VIEWERS {
                    continue;
                }
                let (tx, rx) = sync_channel::<Arc<[u8]>>(QUEUE);
                let mut c = c;
                let t = std::thread::Builder::new().name("media-viewer".into()).spawn(move || {
                    while let Ok(f) = rx.recv() {
                        if c.write_all(&f).is_err() {
                            return;
                        }
                    }
                });
                if t.is_ok() {
                    v.push(Viewer { tx, synced: false });
                }
            }
        })?;
        Ok(Self { path, viewers, format: (0, 0) })
    }
}
