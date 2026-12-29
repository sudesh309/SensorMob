use base64::{engine::general_purpose::STANDARD, Engine};

pub const VERSION: u8 = 1;
pub const MAX_PAYLOAD: usize = 150;
const HEADER: usize = 6;
pub(crate) const FLAG_ACK: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("not base64")]
    Encoding,
    #[error("bad length")]
    Length,
    #[error("unsupported bridge version {0}")]
    Version(u8),
    #[error("checksum mismatch")]
    Crc,
    #[error("malformed payload")]
    Payload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Type {
    Hello = 1,
    SensorInfo = 2,
    Samples = 3,
    Health = 4,
    Fault = 5,
    TimeResponse = 6,
    Welcome = 0x40,
    Config = 0x41,
    TimeRequest = 0x42,
    Ack = 0x80,
    Nack = 0x81,
}

impl Type {
    fn from_u8(v: u8) -> Option<Self> {
        use Type::*;
        [Hello, SensorInfo, Samples, Health, Fault, TimeResponse, Welcome, Config, TimeRequest, Ack, Nack]
            .into_iter()
            .find(|t| *t as u8 == v)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// `None` for types introduced by newer firmware.
    pub kind: Option<Type>,
    pub seq: u16,
    pub flags: u8,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn encode(kind: Type, seq: u16, flags: u8, payload: &[u8]) -> String {
        assert!(payload.len() <= MAX_PAYLOAD);
        let mut v = vec![VERSION, kind as u8];
        v.extend_from_slice(&seq.to_le_bytes());
        v.extend_from_slice(&[flags, payload.len() as u8]);
        v.extend_from_slice(payload);
        v.extend_from_slice(&crc32fast::hash(&v).to_le_bytes());
        STANDARD.encode(v)
    }

    pub fn decode(text: &str) -> Result<Self, FrameError> {
        if text.len() > (HEADER + MAX_PAYLOAD + 4).div_ceil(3) * 4 {
            return Err(FrameError::Length);
        }
        let b = STANDARD.decode(text).map_err(|_| FrameError::Encoding)?;
        if b.len() < HEADER + 4 || b.len() != HEADER + b[5] as usize + 4 {
            return Err(FrameError::Length);
        }
        let (body, crc) = b.split_at(b.len() - 4);
        if crc32fast::hash(body).to_le_bytes() != crc {
            return Err(FrameError::Crc);
        }
        if b[0] != VERSION {
            return Err(FrameError::Version(b[0]));
        }
        Ok(Self {
            kind: Type::from_u8(b[1]),
            seq: u16::from_le_bytes([b[2], b[3]]),
            flags: b[4],
            payload: body[HEADER..].to_vec(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Adc,
    Gpio,
    I2c,
    Spi,
    Simulated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    None,
    UnknownSensor,
    Rate,
    Hardware,
    Other(u8),
}

impl Fault {
    pub fn from_code(c: u8) -> Self {
        match c {
            0 => Self::None,
            1 => Self::UnknownSensor,
            2 => Self::Rate,
            3 => Self::Hardware,
            o => Self::Other(o),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct McuSensorInfo {
    pub id: u8,
    pub method: Method,
    pub float: bool,
    pub channels: u8,
    pub range_min: Option<f32>,
    pub range_max: Option<f32>,
    pub resolution: Option<f32>,
    pub max_rate_hz: f64,
    pub name: String,
    pub kind: String,
    pub unit: String,
}

pub(crate) struct Cursor<'a>(pub &'a [u8]);

impl<'a> Cursor<'a> {
    pub fn take(&mut self, n: usize) -> Result<&'a [u8], FrameError> {
        if self.0.len() < n {
            return Err(FrameError::Payload);
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    pub fn u8(&mut self) -> Result<u8, FrameError> {
        Ok(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16, FrameError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().expect("2 bytes")))
    }
    pub fn u32(&mut self) -> Result<u32, FrameError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4 bytes")))
    }
    pub fn u64(&mut self) -> Result<u64, FrameError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("8 bytes")))
    }
    fn f32(&mut self) -> Result<f32, FrameError> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn text(&mut self, may_be_empty: bool) -> Result<String, FrameError> {
        let n = self.u8()? as usize;
        let s = std::str::from_utf8(self.take(n)?).map_err(|_| FrameError::Payload)?;
        if (s.is_empty() && !may_be_empty) || s.chars().any(char::is_control) {
            return Err(FrameError::Payload);
        }
        Ok(s.to_owned())
    }
    pub fn end(self) -> Result<(), FrameError> {
        self.0.is_empty().then_some(()).ok_or(FrameError::Payload)
    }
}

impl McuSensorInfo {
    pub(crate) fn decode(p: &[u8]) -> Result<Self, FrameError> {
        let mut c = Cursor(p);
        let known = |f: f32| f.is_finite().then_some(f);
        let s = Self {
            id: c.u8()?,
            method: match c.u8()? {
                0 => Method::Adc,
                1 => Method::Gpio,
                2 => Method::I2c,
                3 => Method::Spi,
                4 => Method::Simulated,
                _ => return Err(FrameError::Payload),
            },
            float: match c.u8()? {
                0 => true,
                1 => false,
                _ => return Err(FrameError::Payload),
            },
            channels: c.u8()?,
            range_min: known(c.f32()?),
            range_max: known(c.f32()?),
            resolution: known(c.f32()?),
            max_rate_hz: c.u32()? as f64 / 1000.0,
            name: c.text(false)?,
            kind: c.text(false)?,
            unit: c.text(true)?,
        };
        c.end()?;
        if s.id == 0 || !(1..=32).contains(&s.channels) || s.max_rate_hz <= 0.0 {
            return Err(FrameError::Payload);
        }
        Ok(s)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum McuValues {
    F32(Vec<f32>),
    I32(Vec<i32>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct McuSample {
    pub sensor: u8,
    pub sequence: u32,
    /// MCU uptime clock.
    pub timestamp_us: u64,
    pub values: McuValues,
}

pub(crate) fn decode_samples(p: &[u8]) -> Result<Vec<McuSample>, FrameError> {
    let mut c = Cursor(p);
    let (sensor, dtype, ch, count) = (c.u8()?, c.u8()?, c.u8()?, c.u8()?);
    let (seq, t0) = (c.u32()?, c.u64()?);
    if ch == 0 || count == 0 || dtype > 1 {
        return Err(FrameError::Payload);
    }
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count as u32 {
        let timestamp_us = t0.checked_add(c.u32()? as u64).ok_or(FrameError::Payload)?;
        let raw = (0..ch).map(|_| c.u32()).collect::<Result<Vec<_>, _>>()?;
        out.push(McuSample {
            sensor,
            sequence: seq.wrapping_add(i),
            timestamp_us,
            values: if dtype == 0 {
                McuValues::F32(raw.into_iter().map(f32::from_bits).collect())
            } else {
                McuValues::I32(raw.into_iter().map(|v| v as i32).collect())
            },
        });
    }
    c.end()?;
    Ok(out)
}
