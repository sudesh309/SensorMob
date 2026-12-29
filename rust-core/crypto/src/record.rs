//! Record protection for all traffic after the handshake.
//!
//! ```text
//! u8  format (=1)   u8  channel     u16 epoch     u32 session_index
//! u64 counter       ciphertext      16-byte tag
//! ```
//!
//! The 16-byte record header is the AEAD associated data. The nonce is
//! `channel || 000 || counter`; each (direction, channel, epoch) has its own
//! key, so a nonce can only repeat if a 64-bit counter wraps, which is refused.
//!
//! Keys ratchet forward with HKDF, so an old key cannot be derived from a
//! newer one. A compromise is healed only by a new handshake, which session
//! expiry forces.

use crate::{hkdf32, CryptoError};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305,
};
use sb_protocol::SessionId;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const HEADER: usize = 16;
/// Bytes added to every plaintext.
pub const RECORD_OVERHEAD: usize = HEADER + 16;
const FORMAT: u8 = 1;
const WINDOW: u64 = 1024;
/// How many epochs a receiver will skip if datagrams of whole epochs were lost.
const MAX_EPOCH_SKIP: u16 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Channel {
    /// In-order byte-stream link; any counter gap is an attack or a bug.
    Reliable = 0,
    /// Datagrams; reordering and loss are normal, replays are rejected.
    Datagram = 1,
}

#[derive(Debug, Clone, Copy)]
pub struct RotationPolicy {
    pub max_records: u64,
    pub max_age: Duration,
}

impl Default for RotationPolicy {
    fn default() -> Self {
        Self { max_records: 1 << 20, max_age: Duration::from_secs(600) }
    }
}

type Secret = Zeroizing<[u8; 32]>;

fn cipher(secret: &Secret) -> ChaCha20Poly1305 {
    let key = hkdf32(b"", secret.as_slice(), b"sensbridge v1 key");
    ChaCha20Poly1305::new_from_slice(key.as_slice()).expect("32-byte key")
}

fn next_secret(secret: &Secret) -> Secret {
    hkdf32(b"", secret.as_slice(), b"sensbridge v1 rekey")
}

fn nonce(channel: Channel, counter: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[0] = channel as u8;
    n[4..].copy_from_slice(&counter.to_le_bytes());
    n
}

/// The four directional halves of a session.
pub struct SessionCrypto {
    pub reliable_tx: Sealer,
    pub reliable_rx: Opener,
    pub datagram_tx: Sealer,
    pub datagram_rx: Opener,
}

impl std::fmt::Debug for SessionCrypto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionCrypto(<redacted>)")
    }
}

impl SessionCrypto {
    pub(crate) fn new(root: &Secret, id: SessionId, initiator: bool) -> Self {
        let s = |dir: &str, ch: &str| hkdf32(b"", root.as_slice(), format!("sensbridge v1 {dir} {ch}").as_bytes());
        let (tx, rx) = if initiator { ("i2r", "r2i") } else { ("r2i", "i2r") };
        let index = Self::index_of(id);
        Self {
            reliable_tx: Sealer::new(s(tx, "reliable"), Channel::Reliable, index),
            reliable_rx: Opener::new(s(rx, "reliable"), Channel::Reliable, index),
            datagram_tx: Sealer::new(s(tx, "datagram"), Channel::Datagram, index),
            datagram_rx: Opener::new(s(rx, "datagram"), Channel::Datagram, index),
        }
    }

    /// Routing hint placed in clear in every record.
    pub fn index_of(id: SessionId) -> u32 {
        id.0 as u32
    }

    /// Read the routing hint of an unverified datagram.
    pub fn peek_index(record: &[u8]) -> Option<u32> {
        (record.len() >= RECORD_OVERHEAD && record[0] == FORMAT && record[1] == Channel::Datagram as u8)
            .then(|| u32::from_le_bytes(record[4..8].try_into().expect("4 bytes")))
    }
}

pub struct Sealer {
    secret: Secret,
    cipher: ChaCha20Poly1305,
    channel: Channel,
    index: u32,
    epoch: u16,
    counter: u64,
    policy: RotationPolicy,
    epoch_started: Instant,
}

impl Sealer {
    fn new(secret: Secret, channel: Channel, index: u32) -> Self {
        Self {
            cipher: cipher(&secret),
            secret,
            channel,
            index,
            epoch: 0,
            counter: 0,
            policy: RotationPolicy::default(),
            epoch_started: Instant::now(),
        }
    }

    pub fn set_policy(&mut self, p: RotationPolicy) {
        self.policy = p;
    }
    pub fn epoch(&self) -> u16 {
        self.epoch
    }

    pub fn rotate(&mut self) -> Result<(), CryptoError> {
        self.epoch = self.epoch.checked_add(1).ok_or(CryptoError::Exhausted)?;
        self.secret = next_secret(&self.secret);
        self.cipher = cipher(&self.secret);
        self.counter = 0;
        self.epoch_started = Instant::now();
        Ok(())
    }

    pub fn seal(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        if self.counter >= self.policy.max_records
            || (self.counter > 0 && self.epoch_started.elapsed() >= self.policy.max_age)
        {
            self.rotate()?;
        }
        let mut out = Vec::with_capacity(plaintext.len() + RECORD_OVERHEAD);
        out.extend([FORMAT, self.channel as u8]);
        out.extend(self.epoch.to_le_bytes());
        out.extend(self.index.to_le_bytes());
        out.extend(self.counter.to_le_bytes());
        let ct = self
            .cipher
            .encrypt(&nonce(self.channel, self.counter).into(), Payload { msg: plaintext, aad: &out })
            .map_err(|_| CryptoError::Authentication)?;
        self.counter = self.counter.checked_add(1).ok_or(CryptoError::Exhausted)?;
        out.extend_from_slice(&ct);
        Ok(out)
    }
}

/// Sliding anti-replay window over 64-bit counters.
#[derive(Clone)]
struct ReplayWindow {
    next: u64,
    bits: [u64; (WINDOW / 64) as usize],
}

impl ReplayWindow {
    fn new() -> Self {
        Self { next: 0, bits: [0; (WINDOW / 64) as usize] }
    }
    fn slot(c: u64) -> (usize, u64) {
        (((c / 64) % (WINDOW / 64)) as usize, 1 << (c % 64))
    }
    fn acceptable(&self, c: u64) -> bool {
        if c >= self.next {
            return c != u64::MAX;
        }
        // One 64-bit word is sacrificed so whole words can be recycled.
        if self.next - c > WINDOW - 64 {
            return false;
        }
        let (w, b) = Self::slot(c);
        self.bits[w] & b == 0
    }
    fn mark(&mut self, c: u64) {
        if c >= self.next {
            // Clear every word entered since the previous newest counter.
            let from = if self.next == 0 { 0 } else { (self.next - 1) / 64 + 1 };
            let to = c / 64;
            if to >= from {
                for w in 0..(to - from + 1).min(WINDOW / 64) {
                    self.bits[((to - w) % (WINDOW / 64)) as usize] = 0;
                }
            }
            self.next = c + 1;
        }
        let (w, b) = Self::slot(c);
        self.bits[w] |= b;
    }
}

struct RxEpoch {
    epoch: u16,
    cipher: ChaCha20Poly1305,
    window: ReplayWindow,
}

pub struct Opener {
    secret: Secret,
    current: RxEpoch,
    /// Kept for datagrams that were in flight across a rotation.
    previous: Option<RxEpoch>,
    channel: Channel,
    index: u32,
}

impl Opener {
    fn new(secret: Secret, channel: Channel, index: u32) -> Self {
        Self {
            current: RxEpoch { epoch: 0, cipher: cipher(&secret), window: ReplayWindow::new() },
            secret,
            previous: None,
            channel,
            index,
        }
    }

    pub fn open(&mut self, record: &[u8]) -> Result<Vec<u8>, CryptoError> {
        if record.len() < RECORD_OVERHEAD || record[0] != FORMAT || record[1] != self.channel as u8 {
            return Err(CryptoError::Authentication);
        }
        let epoch = u16::from_le_bytes([record[2], record[3]]);
        let index = u32::from_le_bytes(record[4..8].try_into().expect("4 bytes"));
        let counter = u64::from_le_bytes(record[8..16].try_into().expect("8 bytes"));
        if index != self.index {
            return Err(CryptoError::Authentication);
        }
        let decrypt = |c: &ChaCha20Poly1305| {
            c.decrypt(
                &nonce(self.channel, counter).into(),
                Payload { msg: &record[HEADER..], aad: &record[..HEADER] },
            )
            .map_err(|_| CryptoError::Authentication)
        };

        if epoch == self.current.epoch {
            Self::check(self.channel, &self.current.window, counter)?;
            let pt = decrypt(&self.current.cipher)?;
            self.current.window.mark(counter);
            return Ok(pt);
        }
        if let Some(p) = self.previous.as_mut().filter(|p| p.epoch == epoch) {
            Self::check(self.channel, &p.window, counter)?;
            let pt = decrypt(&p.cipher)?;
            p.window.mark(counter);
            return Ok(pt);
        }
        // Possibly a rotated key: derive tentatively, commit only if it verifies.
        let max_skip = if self.channel == Channel::Reliable { 1 } else { MAX_EPOCH_SKIP };
        let ahead = epoch.checked_sub(self.current.epoch).filter(|d| *d <= max_skip).ok_or(CryptoError::Replay)?;
        let mut window = ReplayWindow::new();
        Self::check(self.channel, &window, counter)?;
        let mut secret = self.secret.clone();
        for _ in 0..ahead {
            secret = next_secret(&secret);
        }
        let c = cipher(&secret);
        let pt = decrypt(&c)?;
        window.mark(counter);
        let old = std::mem::replace(&mut self.current, RxEpoch { epoch, cipher: c, window });
        self.previous = (self.channel == Channel::Datagram).then_some(old);
        self.secret = secret;
        Ok(pt)
    }

    fn check(channel: Channel, w: &ReplayWindow, counter: u64) -> Result<(), CryptoError> {
        let ok = match channel {
            Channel::Reliable => counter == w.next,
            Channel::Datagram => w.acceptable(counter),
        };
        ok.then_some(()).ok_or(CryptoError::Replay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// The bitmap must agree with a plain set for adversarial orderings.
    #[test]
    fn replay_window_matches_reference_model() {
        let mut x = 0x9e3779b97f4a7c15u64;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for _ in 0..200 {
            let (mut w, mut seen, mut base) = (ReplayWindow::new(), HashSet::new(), 0u64);
            for _ in 0..2000 {
                let r = rnd();
                let c = match r % 20 {
                    0 => base + rnd() % 3000,
                    1..=9 => base.saturating_sub(rnd() % 1200),
                    _ => base + 1,
                };
                let in_window = c >= w.next || w.next - c <= WINDOW - 64;
                assert_eq!(w.acceptable(c), in_window && !seen.contains(&c), "counter {c}, next {}", w.next);
                if w.acceptable(c) {
                    w.mark(c);
                    seen.insert(c);
                }
                base = base.max(c);
            }
        }
    }
}
