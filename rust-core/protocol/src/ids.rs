use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// Self-certifying device identity: the first 16 bytes of
/// SHA-256(static X25519 public key). Computed in `sb-crypto`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct DeviceId(pub [u8; 16]);

impl DeviceId {
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
    /// First 8 hex digits, for logs and directory names.
    pub fn short(&self) -> String {
        self.to_hex()[..8].to_owned()
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceId({})", self.short())
    }
}

impl FromStr for DeviceId {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let b = s.as_bytes();
        if b.len() != 32 {
            return Err("device id must be 32 hex digits");
        }
        let nib = |c: u8| (c as char).to_digit(16).ok_or("device id must be hexadecimal");
        let mut out = [0u8; 16];
        for (i, o) in out.iter_mut().enumerate() {
            *o = (nib(b[2 * i])? << 4 | nib(b[2 * i + 1])?) as u8;
        }
        Ok(Self(out))
    }
}

// Hex text in JSON (manifests), raw bytes in postcard (wire).
impl Serialize for DeviceId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() {
            s.serialize_str(&self.to_hex())
        } else {
            self.0.serialize(s)
        }
    }
}

impl<'de> Deserialize<'de> for DeviceId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if d.is_human_readable() {
            String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
        } else {
            <[u8; 16]>::deserialize(d).map(Self)
        }
    }
}

macro_rules! numeric_id {
    ($(#[$m:meta])* $name:ident, $t:ty) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub $t);
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.0.fmt(f) }
        }
    };
}

numeric_id!(
    /// Identifies one authenticated session; derived from the handshake hash.
    SessionId, u64);
numeric_id!(
    /// Identifies one stream within the publishing device. Stable across reconnects.
    StreamId, u32);
numeric_id!(
    /// Identifies one sensor within a device. Zero means "not a sensor".
    SensorId, u32);

/// Camera streams live in the upper half of the stream-ID space so a sensor
/// and a camera of one device can never collide.
pub const CAMERA_STREAM_BASE: u32 = 0x8000_0000;

impl StreamId {
    pub fn for_sensor(id: SensorId) -> Self {
        Self(id.0 & !CAMERA_STREAM_BASE)
    }
    pub fn for_camera(id: u32) -> Self {
        Self(CAMERA_STREAM_BASE | id)
    }
    pub fn is_camera(&self) -> bool {
        self.0 & CAMERA_STREAM_BASE != 0
    }
    pub fn sensor(&self) -> Option<SensorId> {
        (!self.is_camera()).then_some(SensorId(self.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_id_text_round_trip() {
        let id = DeviceId([0xab; 16]);
        assert_eq!(id.to_hex().parse::<DeviceId>().unwrap(), id);
        assert!("xyz".parse::<DeviceId>().is_err());
        assert!("é".repeat(16).parse::<DeviceId>().is_err());
        let j = serde_json::to_string(&id).unwrap();
        assert_eq!(serde_json::from_str::<DeviceId>(&j).unwrap(), id);
    }
}
