//! Session establishment.
//!
//! ```text
//! C -> S  ClientHello   (magic, version range, mode)        plaintext
//! S -> C  ServerHello   (magic, chosen version | reject)    plaintext
//! C -> S  noise 1
//! S -> C  noise 2
//! C -> S  noise 3       (pairing only)
//! ```
//!
//! Both hellos form the Noise prologue, so tampering with version or mode makes
//! the handshake fail (downgrade protection).
//!
//! * Pairing: `Noise_XXpsk3_25519_ChaChaPoly_SHA256`; PSK from the one-time code.
//! * Session: `Noise_IK_25519_ChaChaPoly_SHA256`; both static keys are pinned.
//!
//! IK message 1 can be replayed, so it carries no data and the responder must
//! not treat the session as live until the first record authenticates.

use crate::{hkdf32, record::SessionCrypto, CryptoError, Identity, PairingCode};
use sb_protocol::{negotiate_version, DeviceId, SessionId, PROTOCOL_MAX, PROTOCOL_MIN};
use snow::{Builder, HandshakeState};
use zeroize::Zeroizing;

pub const MAX_HANDSHAKE_MESSAGE: usize = 512;
const MAGIC: &[u8; 4] = b"SBRG";
const PAIR: &str = "Noise_XXpsk3_25519_ChaChaPoly_SHA256";
const SESSION: &str = "Noise_IK_25519_ChaChaPoly_SHA256";
const MAX_NAME: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum HandshakeMode {
    Pair = 1,
    Session = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RejectReason {
    Version = 1,
    /// Pairing is not enabled on the responder, or its attempts are used up.
    PairingClosed = 2,
    Busy = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientHello {
    pub versions: (u8, u8),
    pub mode: HandshakeMode,
}

impl ClientHello {
    pub fn new(mode: HandshakeMode) -> Self {
        Self { versions: (PROTOCOL_MIN, PROTOCOL_MAX), mode }
    }
    pub fn encode(&self) -> Vec<u8> {
        let mut v = MAGIC.to_vec();
        v.extend([b'C', self.versions.0, self.versions.1, self.mode as u8]);
        v
    }
    pub fn decode(b: &[u8]) -> Result<Self, CryptoError> {
        match b {
            [m @ .., b'C', lo, hi, mode] if m == MAGIC => Ok(Self {
                versions: (*lo, *hi),
                mode: match mode {
                    1 => HandshakeMode::Pair,
                    2 => HandshakeMode::Session,
                    _ => return Err(CryptoError::Malformed),
                },
            }),
            _ => Err(CryptoError::Malformed),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerHello {
    Accept { version: u8 },
    Reject(RejectReason),
}

impl ServerHello {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = MAGIC.to_vec();
        match self {
            Self::Accept { version } => v.extend([b'S', 0, *version]),
            Self::Reject(r) => v.extend([b'S', *r as u8, 0]),
        }
        v
    }
    pub fn decode(b: &[u8]) -> Result<Self, CryptoError> {
        match b {
            [m @ .., b'S', status, version] if m == MAGIC => Ok(match status {
                0 => Self::Accept { version: *version },
                1 => Self::Reject(RejectReason::Version),
                2 => Self::Reject(RejectReason::PairingClosed),
                3 => Self::Reject(RejectReason::Busy),
                _ => return Err(CryptoError::Malformed),
            }),
            _ => Err(CryptoError::Malformed),
        }
    }
}

/// Result of a completed handshake.
///
/// Not yet *confirmed*: the pairing initiator has no proof that the peer knew
/// the code, and a session responder may be looking at a replayed message 1,
/// until one record from the peer opens successfully. Callers must exchange
/// one record in each direction before trusting or using the session.
#[derive(Debug)]
pub struct Established {
    pub version: u8,
    pub session_id: SessionId,
    pub peer_public_key: [u8; 32],
    pub peer_id: DeviceId,
    /// Peer's self-chosen name; authenticated, but still untrusted text.
    pub peer_name: String,
    pub crypto: SessionCrypto,
}

fn noise(e: snow::Error) -> CryptoError {
    // Details go nowhere: they could help an attacker and never help a user.
    let _ = e;
    CryptoError::Handshake
}

fn write(h: &mut HandshakeState, payload: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let mut buf = vec![0u8; MAX_HANDSHAKE_MESSAGE];
    let n = h.write_message(payload, &mut buf).map_err(noise)?;
    buf.truncate(n);
    Ok(buf)
}

fn read(h: &mut HandshakeState, msg: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if msg.len() > MAX_HANDSHAKE_MESSAGE {
        return Err(CryptoError::Malformed);
    }
    let mut buf = vec![0u8; MAX_HANDSHAKE_MESSAGE];
    let n = h.read_message(msg, &mut buf).map_err(noise)?;
    buf.truncate(n);
    Ok(buf)
}

fn name_payload(name: &str) -> &[u8] {
    let mut end = name.len().min(MAX_NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name.as_bytes()[..end]
}

fn parse_name(b: Vec<u8>) -> Result<String, CryptoError> {
    let s = String::from_utf8(b).map_err(|_| CryptoError::Malformed)?;
    if s.len() > MAX_NAME || s.chars().any(char::is_control) {
        return Err(CryptoError::Malformed);
    }
    Ok(s)
}

fn finish(mut h: HandshakeState, version: u8, initiator: bool, peer_name: String) -> Result<Established, CryptoError> {
    let peer_public_key: [u8; 32] =
        h.get_remote_static().and_then(|k| k.try_into().ok()).ok_or(CryptoError::Handshake)?;
    let hash = h.get_handshake_hash().to_vec();
    let (a, b) = h.dangerously_get_raw_split();
    let (a, b) = (Zeroizing::new(a), Zeroizing::new(b));
    let mut ikm = Zeroizing::new([0u8; 64]);
    ikm[..32].copy_from_slice(a.as_slice());
    ikm[32..].copy_from_slice(b.as_slice());
    let root = hkdf32(&hash, ikm.as_slice(), b"sensbridge v1 root");
    let sid = hkdf32(&hash, b"", b"sensbridge v1 session id");
    let session_id = SessionId(u64::from_le_bytes(sid[..8].try_into().expect("8 bytes")));
    Ok(Established {
        version,
        session_id,
        peer_public_key,
        peer_id: crate::device_id_from_public_key(&peer_public_key),
        peer_name,
        crypto: SessionCrypto::new(&root, session_id, initiator),
    })
}

/// Connecting side.
pub struct Initiator {
    hello: ClientHello,
    kind: InitKind,
    name: String,
    noise: Option<(HandshakeState, u8)>,
}

enum InitKind {
    Pair(PairingCode),
    Session([u8; 32]),
}

impl Initiator {
    pub fn pair(code: PairingCode, name: &str) -> Self {
        Self { hello: ClientHello::new(HandshakeMode::Pair), kind: InitKind::Pair(code), name: name.into(), noise: None }
    }
    /// `peer_public_key` is the key pinned when the devices were paired.
    pub fn session(peer_public_key: [u8; 32], name: &str) -> Self {
        Self {
            hello: ClientHello::new(HandshakeMode::Session),
            kind: InitKind::Session(peer_public_key),
            name: name.into(),
            noise: None,
        }
    }
    pub fn mode(&self) -> HandshakeMode {
        self.hello.mode
    }
    /// Offer no version above `max`.
    pub fn limit_version(mut self, max: u8) -> Self {
        self.hello.versions.1 = max.clamp(self.hello.versions.0, self.hello.versions.1);
        self
    }
    pub fn client_hello(&self) -> Vec<u8> {
        self.hello.encode()
    }

    /// Consume ServerHello, produce noise message 1.
    pub fn on_server_hello(&mut self, id: &Identity, msg: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let version = match ServerHello::decode(msg)? {
            ServerHello::Accept { version } => version,
            ServerHello::Reject(r) => return Err(CryptoError::Rejected(r)),
        };
        if version < self.hello.versions.0 || version > self.hello.versions.1 {
            return Err(CryptoError::Version);
        }
        let prologue = [self.hello.encode().as_slice(), msg].concat();
        let secret = id.export_secret();
        let mut h = match &self.kind {
            InitKind::Pair(code) => Builder::new(PAIR.parse().map_err(noise)?)
                .prologue(&prologue)
                .map_err(noise)?
                .local_private_key(secret.as_slice())
                .map_err(noise)?
                .psk(3, &code.psk())
                .map_err(noise)?
                .build_initiator()
                .map_err(noise)?,
            InitKind::Session(peer) => Builder::new(SESSION.parse().map_err(noise)?)
                .prologue(&prologue)
                .map_err(noise)?
                .local_private_key(secret.as_slice())
                .map_err(noise)?
                .remote_public_key(peer)
                .map_err(noise)?
                .build_initiator()
                .map_err(noise)?,
        };
        let m = write(&mut h, &[])?;
        self.noise = Some((h, version));
        Ok(m)
    }

    /// Consume noise message 2. The second element is message 3, if any.
    pub fn on_message2(mut self, msg: &[u8]) -> Result<(Established, Option<Vec<u8>>), CryptoError> {
        let (mut h, version) = self.noise.take().ok_or(CryptoError::Handshake)?;
        let peer_name = parse_name(read(&mut h, msg)?)?;
        let m3 = match self.kind {
            InitKind::Pair(_) => Some(write(&mut h, name_payload(&self.name))?),
            InitKind::Session(_) => None,
        };
        Ok((finish(h, version, true, peer_name)?, m3))
    }
}

/// Accepting side.
pub struct Responder {
    noise: HandshakeState,
    mode: HandshakeMode,
    version: u8,
    name: String,
}

impl Responder {
    /// Decide on a ClientHello. `pairing` is the active code, if any.
    /// Returns the ServerHello to send, plus the responder when accepted.
    pub fn accept(
        id: &Identity,
        client_hello: &[u8],
        pairing: Option<&PairingCode>,
        name: &str,
    ) -> Result<(Vec<u8>, Result<Self, RejectReason>), CryptoError> {
        let hello = ClientHello::decode(client_hello)?;
        let reject = |r| Ok((ServerHello::Reject(r).encode(), Err(r)));
        let Some(version) = negotiate_version((PROTOCOL_MIN, PROTOCOL_MAX), hello.versions) else {
            return reject(RejectReason::Version);
        };
        let server_hello = ServerHello::Accept { version }.encode();
        let prologue = [client_hello, &server_hello].concat();
        let secret = id.export_secret();
        let pattern = match hello.mode {
            HandshakeMode::Pair => PAIR,
            HandshakeMode::Session => SESSION,
        };
        let b = Builder::new(pattern.parse().map_err(noise)?)
            .prologue(&prologue)
            .map_err(noise)?
            .local_private_key(secret.as_slice())
            .map_err(noise)?;
        let noise_state = match hello.mode {
            HandshakeMode::Session => b.build_responder().map_err(noise)?,
            HandshakeMode::Pair => {
                let Some(code) = pairing else {
                    return reject(RejectReason::PairingClosed);
                };
                let psk = code.psk();
                b.psk(3, &psk).map_err(noise)?.build_responder().map_err(noise)?
            }
        };
        Ok((server_hello, Ok(Self { noise: noise_state, mode: hello.mode, version, name: name.into() })))
    }

    pub fn mode(&self) -> HandshakeMode {
        self.mode
    }

    /// Consume noise message 1. For sessions, `is_trusted` is checked on the
    /// now-decrypted peer key *before* anything is sent back.
    pub fn on_message1(
        mut self,
        msg: &[u8],
        is_trusted: impl FnOnce(&[u8; 32]) -> bool,
    ) -> Result<(Vec<u8>, ResponderNext), CryptoError> {
        read(&mut self.noise, msg)?;
        match self.mode {
            HandshakeMode::Pair => {
                let m2 = write(&mut self.noise, name_payload(&self.name))?;
                Ok((m2, ResponderNext::AwaitMessage3(Box::new(self))))
            }
            HandshakeMode::Session => {
                let key: [u8; 32] =
                    self.noise.get_remote_static().and_then(|k| k.try_into().ok()).ok_or(CryptoError::Handshake)?;
                if !is_trusted(&key) {
                    return Err(CryptoError::UntrustedPeer);
                }
                let m2 = write(&mut self.noise, name_payload(&self.name))?;
                Ok((m2, ResponderNext::Done(Box::new(finish(self.noise, self.version, false, String::new())?))))
            }
        }
    }

    /// Consume pairing message 3. Success proves the peer knew the code.
    pub fn on_message3(mut self, msg: &[u8]) -> Result<Established, CryptoError> {
        let peer_name = parse_name(read(&mut self.noise, msg)?)?;
        finish(self.noise, self.version, false, peer_name)
    }
}

pub enum ResponderNext {
    AwaitMessage3(Box<Responder>),
    Done(Box<Established>),
}
