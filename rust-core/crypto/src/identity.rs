use crate::{random_bytes, CryptoError};
use sb_protocol::DeviceId;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

/// Long-term X25519 identity of this device.
pub struct Identity {
    secret: StaticSecret,
    public: [u8; 32],
}

/// Device ID = first 16 bytes of SHA-256(public key), so an ID cannot be
/// claimed without the matching key.
pub fn device_id_from_public_key(public: &[u8; 32]) -> DeviceId {
    let h = Sha256::digest(public);
    DeviceId(h[..16].try_into().expect("digest is 32 bytes"))
}

impl Identity {
    pub fn generate() -> Result<Self, CryptoError> {
        Ok(Self::from_secret(&Zeroizing::new(random_bytes::<32>()?)))
    }

    fn from_secret(bytes: &[u8; 32]) -> Self {
        let secret = StaticSecret::from(*bytes);
        let public = PublicKey::from(&secret).to_bytes();
        Self { secret, public }
    }

    /// Restore from [`Identity::export_secret`].
    pub fn import_secret(bytes: &[u8]) -> Result<Self, CryptoError> {
        let b: Zeroizing<[u8; 32]> = Zeroizing::new(bytes.try_into().map_err(|_| CryptoError::Identity)?);
        if b.iter().all(|x| *x == 0) {
            return Err(CryptoError::Identity);
        }
        Ok(Self::from_secret(&b))
    }

    /// Raw private key, for platform secure storage only (0600 file on Linux,
    /// Keystore-wrapped blob on Android).
    pub fn export_secret(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.secret.to_bytes())
    }

    pub fn public_key(&self) -> &[u8; 32] {
        &self.public
    }

    pub fn device_id(&self) -> DeviceId {
        device_id_from_public_key(&self.public)
    }

    /// Load the identity file, creating it with mode 0600 when absent.
    pub fn load_or_create(path: &std::path::Path) -> Result<Self, CryptoError> {
        match std::fs::read(path) {
            Ok(b) => Self::import_secret(&Zeroizing::new(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let id = Self::generate()?;
                crate::trust::write_private(path, id.export_secret().as_slice())?;
                Ok(id)
            }
            Err(e) => Err(e.into()),
        }
    }
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Identity({})", self.device_id().short())
    }
}
