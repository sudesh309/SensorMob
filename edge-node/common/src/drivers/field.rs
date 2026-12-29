//! Decodes values from register or SPI response bytes as configured.

use serde::Deserialize;
use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Endian {
    #[default]
    Big,
    Little,
}

fn one() -> f64 {
    1.0
}
fn two() -> usize {
    2
}

/// value = (raw >> shift, lowest `bits` bits, sign-extended if `signed`)
///         * scale + offset
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub channel: String,
    /// First byte in the response.
    #[serde(default)]
    pub byte: usize,
    /// Bytes to combine, 1 to 8.
    #[serde(default = "two")]
    pub bytes: usize,
    #[serde(default)]
    pub endian: Endian,
    #[serde(default)]
    pub shift: u32,
    /// Default: everything left after `shift`.
    #[serde(default)]
    pub bits: Option<u32>,
    #[serde(default)]
    pub signed: bool,
    #[serde(default = "one")]
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
}

impl Field {
    pub fn validate(&self, response: usize) -> Result<(), String> {
        let width = self.bytes as u32 * 8;
        let bits = self.bits.unwrap_or(width.saturating_sub(self.shift));
        if !(1..=8).contains(&self.bytes) || self.byte + self.bytes > response {
            return Err(format!("channel {}: bytes outside the {response}-byte response", self.channel));
        }
        if bits == 0 || self.shift + bits > width {
            return Err(format!("channel {}: shift and bits exceed {width} bits", self.channel));
        }
        if !self.scale.is_finite() || !self.offset.is_finite() {
            return Err(format!("channel {}: scale and offset must be finite", self.channel));
        }
        Ok(())
    }

    /// `data` must have the length given to [`Field::validate`].
    pub fn decode(&self, data: &[u8]) -> f64 {
        let b = &data[self.byte..self.byte + self.bytes];
        let fold = |a: u64, b: &u8| a << 8 | *b as u64;
        let raw = match self.endian {
            Endian::Big => b.iter().fold(0, fold),
            Endian::Little => b.iter().rev().fold(0, fold),
        };
        let bits = self.bits.unwrap_or(self.bytes as u32 * 8 - self.shift);
        let up = 64 - bits;
        let v = (raw >> self.shift) << up;
        let n = if self.signed { (v as i64 >> up) as f64 } else { (v >> up) as f64 };
        n * self.scale + self.offset
    }
}

pub fn decode_all(fields: &[Field], data: &[u8]) -> io::Result<sb_protocol::SampleValues> {
    Ok(sb_protocol::SampleValues::F64(fields.iter().map(|f| f.decode(data)).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn f(t: &str) -> Field {
        toml::from_str(&format!("channel='v'\n{t}")).unwrap()
    }
    #[test]
    fn decoding() {
        assert_eq!(f("signed=true\nscale=0.5\noffset=1").decode(&[0xff, 0xfe]), 0.0);
        assert_eq!(f("endian='little'").decode(&[0x34, 0x12]), 0x1234 as f64);
        // TMP102 layout: 12 bits, left aligned, signed, 1/16 degC.
        assert_eq!(f("shift=4\nsigned=true\nscale=0.0625").decode(&[0xe7, 0x00]), -25.0);
        // MCP3008 layout: the 10-bit result ends the 3-byte response.
        assert_eq!(f("bytes=3\nbits=10").decode(&[0xff, 0xfe, 0x01]), 513.0);
        assert_eq!(f("bytes=8\nsigned=true").decode(&[0xff; 8]), -1.0);
    }
    #[test]
    fn invalid_layouts_are_refused() {
        for t in ["byte=1", "bytes=0", "bytes=9", "shift=16", "bits=17", "shift=8\nbits=9", "bits=0", "scale=inf"] {
            assert!(f(t).validate(2).is_err(), "{t}");
        }
        assert!(f("").validate(2).is_ok());
    }
}
