//! Device identity, authenticated pairing, session handshake and record layer.
//!
//! No primitive is implemented here. Handshakes are Noise patterns run by
//! `snow`; record protection is ChaCha20-Poly1305 with HKDF-SHA256 derived,
//! directional keys. The security argument is in `docs/SECURITY.md`.

mod handshake;
mod identity;
mod pairing;
mod record;
mod trust;

pub use handshake::{
    ClientHello, Established, HandshakeMode, Initiator, RejectReason, Responder, ResponderNext, ServerHello, MAX_HANDSHAKE_MESSAGE,
};
pub use identity::{device_id_from_public_key, Identity};
pub use pairing::PairingCode;
pub use record::{Channel, Opener, RotationPolicy, Sealer, SessionCrypto, RECORD_OVERHEAD};
pub use trust::{TrustStore, TrustedPeer};

#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    #[error("handshake failed")]
    Handshake,
    #[error("malformed handshake message")]
    Malformed,
    #[error("no common protocol version")]
    Version,
    #[error("peer rejected the handshake: {0:?}")]
    Rejected(RejectReason),
    #[error("peer is not paired with this device")]
    UntrustedPeer,
    #[error("record authentication failed")]
    Authentication,
    #[error("replayed or out-of-window record")]
    Replay,
    #[error("session key material exhausted; a new handshake is required")]
    Exhausted,
    #[error("invalid pairing code")]
    PairingCode,
    #[error("system random number generator failed")]
    Random,
    #[error("stored identity is invalid")]
    Identity,
    #[error("trust store: {0}")]
    Store(#[from] std::io::Error),
}

pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N], CryptoError> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|_| CryptoError::Random)?;
    Ok(b)
}

/// HKDF-SHA256 (extract + expand) to a fixed-size zeroizing output.
pub(crate) fn hkdf32(salt: &[u8], ikm: &[u8], info: &[u8]) -> zeroize::Zeroizing<[u8; 32]> {
    let mut out = zeroize::Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<sha2::Sha256>::new(Some(salt), ikm)
        .expand(info, out.as_mut_slice())
        .expect("32 bytes is a valid HKDF-SHA256 length");
    out
}
