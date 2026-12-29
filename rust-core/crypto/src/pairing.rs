use crate::{hkdf32, random_bytes, CryptoError};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Crockford base32: no I, L, O, U.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const LEN: usize = 16;

/// One-time out-of-band secret: 16 base32 symbols = 80 random bits.
///
/// 80 bits (instead of a 6-digit PIN) because an active attacker can capture
/// one PSK-protected handshake message and test guesses offline.
#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct PairingCode([u8; LEN]);

impl PairingCode {
    pub fn generate() -> Result<Self, CryptoError> {
        let r = Zeroizing::new(random_bytes::<LEN>()?);
        // 256 is a multiple of 32, so masking is unbiased.
        Ok(Self(std::array::from_fn(|i| ALPHABET[(r[i] & 31) as usize])))
    }

    /// Accepts lower case, separators and the usual look-alikes (O/0, I/L/1).
    pub fn parse(text: &str) -> Result<Self, CryptoError> {
        let mut out = [0u8; LEN];
        let mut n = 0;
        for c in text.chars().filter(|c| !matches!(c, '-' | ' ')) {
            let c = match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            };
            if n == LEN || !c.is_ascii() || !ALPHABET.contains(&(c as u8)) {
                return Err(CryptoError::PairingCode);
            }
            out[n] = c as u8;
            n += 1;
        }
        if n == LEN {
            Ok(Self(out))
        } else {
            Err(CryptoError::PairingCode)
        }
    }

    /// `XXXX-XXXX-XXXX-XXXX`, for showing to the user. Never log this.
    pub fn display(&self) -> Zeroizing<String> {
        let mut s = String::with_capacity(LEN + 3);
        for (i, c) in self.0.iter().enumerate() {
            if i > 0 && i % 4 == 0 {
                s.push('-');
            }
            s.push(*c as char);
        }
        Zeroizing::new(s)
    }

    pub(crate) fn psk(&self) -> Zeroizing<[u8; 32]> {
        hkdf32(b"SensBridge pairing v1", &self.0, b"noise psk")
    }
}

impl std::fmt::Debug for PairingCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairingCode(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_text_is_tolerant_but_strict_on_length() {
        let c = PairingCode::generate().unwrap();
        let shown = c.display();
        assert_eq!(shown.len(), 19);
        assert_eq!(PairingCode::parse(&shown.to_lowercase()).unwrap().0, c.0);
        assert_eq!(PairingCode::parse("oil0-0000-0000-0000").unwrap().0, *b"0110000000000000");
        assert!(PairingCode::parse("0000").is_err());
        assert!(PairingCode::parse("0000-0000-0000-00000").is_err());
        assert!(PairingCode::parse("0000-0000-0000-000é").is_err());
        assert!(!format!("{c:?}").contains(shown.as_str()));
    }
}
