//! Compact sensor sample batches, used unchanged on the wire and on disk.
//!
//! ```text
//! u8  format (=1)      u8  value type (0=f32 1=f64 2=i32 3=i64)
//! u8  channels (1..32) u8  reserved (0)
//! u16 count (1..1024)  u16 reserved (0)
//! u64 first_sequence   u64 first_timestamp_ns
//! count * { u32 delta_ns_from_first, i8 accuracy, channels * value }
//! ```

use crate::{model::MAX_CHANNELS, DataType, ProtocolError, Reader};

pub const MAX_SAMPLES_PER_BATCH: usize = 1024;
pub const BATCH_HEADER_LEN: usize = 24;
const FORMAT: u8 = 1;

/// Android-style accuracy: -1 no contact, 0 unreliable .. 3 high.
/// `ACCURACY_UNKNOWN` when the source does not report one.
pub const ACCURACY_UNKNOWN: i8 = i8::MIN;

#[derive(Debug, Clone, PartialEq)]
pub enum SampleValues {
    F32(Vec<f32>),
    F64(Vec<f64>),
    I32(Vec<i32>),
    I64(Vec<i64>),
}

impl SampleValues {
    pub fn data_type(&self) -> DataType {
        match self {
            Self::F32(_) => DataType::F32,
            Self::F64(_) => DataType::F64,
            Self::I32(_) => DataType::I32,
            Self::I64(_) => DataType::I64,
        }
    }
    pub fn len(&self) -> usize {
        match self {
            Self::F32(v) => v.len(),
            Self::F64(v) => v.len(),
            Self::I32(v) => v.len(),
            Self::I64(v) => v.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Lossy view for display.
    pub fn to_f64(&self) -> Vec<f64> {
        match self {
            Self::F32(v) => v.iter().map(|x| *x as f64).collect(),
            Self::F64(v) => v.clone(),
            Self::I32(v) => v.iter().map(|x| *x as f64).collect(),
            Self::I64(v) => v.iter().map(|x| *x as f64).collect(),
        }
    }
    /// Convert doubles into the declared data type of a sensor.
    pub fn from_f64(ty: DataType, v: &[f64]) -> Self {
        match ty {
            DataType::F32 => Self::F32(v.iter().map(|x| *x as f32).collect()),
            DataType::F64 => Self::F64(v.to_vec()),
            DataType::I32 => Self::I32(v.iter().map(|x| *x as i32).collect()),
            DataType::I64 => Self::I64(v.iter().map(|x| *x as i64).collect()),
        }
    }
    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::F32(v) => v.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes())),
            Self::F64(v) => v.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes())),
            Self::I32(v) => v.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes())),
            Self::I64(v) => v.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes())),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub sequence: u64,
    /// Original acquisition timestamp in the sensor's clock domain.
    pub timestamp_ns: u64,
    pub accuracy: i8,
    pub values: SampleValues,
}

/// Samples with consecutive sequence numbers and identical shape.
#[derive(Debug, Clone, PartialEq)]
pub struct SampleBatch {
    samples: Vec<Sample>,
}

impl SampleBatch {
    pub fn new(first: Sample) -> Result<Self, ProtocolError> {
        if first.values.is_empty() || first.values.len() > MAX_CHANNELS {
            return Err(ProtocolError::Invalid("channel count"));
        }
        Ok(Self { samples: vec![first] })
    }

    /// Append `s` if it fits this batch; otherwise hand it back so the caller
    /// can start a new one. Nothing is ever dropped here.
    pub fn try_push(&mut self, s: Sample) -> Result<(), Sample> {
        let first = &self.samples[0];
        let last = self.samples.last().expect("non-empty");
        let fits = self.samples.len() < MAX_SAMPLES_PER_BATCH
            && Some(s.sequence) == last.sequence.checked_add(1)
            && s.timestamp_ns.checked_sub(first.timestamp_ns).is_some_and(|d| d <= u32::MAX as u64)
            && s.values.data_type() == first.values.data_type()
            && s.values.len() == first.values.len();
        if fits {
            self.samples.push(s);
            Ok(())
        } else {
            Err(s)
        }
    }

    pub fn samples(&self) -> &[Sample] {
        &self.samples
    }
    pub fn into_samples(self) -> Vec<Sample> {
        self.samples
    }
    pub fn len(&self) -> usize {
        self.samples.len()
    }
    pub fn is_empty(&self) -> bool {
        false
    }
    pub fn first(&self) -> &Sample {
        &self.samples[0]
    }
    pub fn last(&self) -> &Sample {
        self.samples.last().expect("non-empty")
    }

    /// Encoded size of a batch of this shape after one more sample.
    pub fn encoded_len_with_one_more(&self) -> usize {
        BATCH_HEADER_LEN + (self.samples.len() + 1) * Self::sample_len(&self.samples[0].values)
    }

    fn sample_len(v: &SampleValues) -> usize {
        let w = match v.data_type() {
            DataType::F32 | DataType::I32 => 4,
            DataType::F64 | DataType::I64 => 8,
        };
        5 + w * v.len()
    }

    pub fn encode(&self) -> Vec<u8> {
        let f = self.first();
        let mut out = Vec::with_capacity(BATCH_HEADER_LEN + self.samples.len() * Self::sample_len(&f.values));
        out.push(FORMAT);
        out.push(match f.values.data_type() {
            DataType::F32 => 0,
            DataType::F64 => 1,
            DataType::I32 => 2,
            DataType::I64 => 3,
        });
        out.push(f.values.len() as u8);
        out.push(0);
        out.extend_from_slice(&(self.samples.len() as u16).to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&f.sequence.to_le_bytes());
        out.extend_from_slice(&f.timestamp_ns.to_le_bytes());
        for s in &self.samples {
            out.extend_from_slice(&((s.timestamp_ns - f.timestamp_ns) as u32).to_le_bytes());
            out.push(s.accuracy as u8);
            s.values.write(&mut out);
        }
        out
    }

    pub fn decode(b: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(b);
        if r.u8()? != FORMAT {
            return Err(ProtocolError::Invalid("sample format version"));
        }
        let ty = match r.u8()? {
            0 => DataType::F32,
            1 => DataType::F64,
            2 => DataType::I32,
            3 => DataType::I64,
            _ => return Err(ProtocolError::Invalid("value type")),
        };
        let ch = r.u8()? as usize;
        let reserved = r.u8()?;
        let count = r.u16()? as usize;
        if ch == 0 || ch > MAX_CHANNELS || count == 0 || count > MAX_SAMPLES_PER_BATCH || reserved != 0 || r.u16()? != 0 {
            return Err(ProtocolError::Invalid("batch header"));
        }
        let seq = r.u64()?;
        let ts = r.u64()?;
        if seq.checked_add(count as u64).is_none() {
            return Err(ProtocolError::Invalid("sequence overflow"));
        }
        let width = if matches!(ty, DataType::F32 | DataType::I32) { 4 } else { 8 };
        let need = count * (5 + ch * width);
        if r.remaining() != need {
            return Err(ProtocolError::Invalid("batch length"));
        }
        let mut samples = Vec::with_capacity(count);
        for i in 0..count as u64 {
            let delta = r.u32()? as u64;
            let accuracy = r.u8()? as i8;
            let mut read = |n| r.take(n);
            macro_rules! vals {
                ($t:ty, $w:expr) => {
                    (0..ch)
                        .map(|_| Ok(<$t>::from_le_bytes(read($w)?.try_into().expect("width"))))
                        .collect::<Result<Vec<$t>, ProtocolError>>()?
                };
            }
            let values = match ty {
                DataType::F32 => SampleValues::F32(vals!(f32, 4)),
                DataType::F64 => SampleValues::F64(vals!(f64, 8)),
                DataType::I32 => SampleValues::I32(vals!(i32, 4)),
                DataType::I64 => SampleValues::I64(vals!(i64, 8)),
            };
            let timestamp_ns = ts.checked_add(delta).ok_or(ProtocolError::Invalid("timestamp overflow"))?;
            samples.push(Sample { sequence: seq + i, timestamp_ns, accuracy, values });
        }
        Ok(Self { samples })
    }
}
