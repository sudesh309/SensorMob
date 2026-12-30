use sb_protocol::*;
use serde::{Deserialize, Serialize};

pub const BRIDGE_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    #[default]
    Producer,
    Consumer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    Unavailable,
    Faulted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Register {
    /// Stable key, unique per producer. The device-wide sensor id is derived
    /// from producer name and key and survives restarts.
    pub sensor: String,
    /// e.g. "temperature"; unknown kinds are kept as free text.
    pub kind: String,
    pub name: String,
    pub unit: String,
    pub channels: Vec<String>,
    /// "f32", "f64", "i32" or "i64".
    pub data_type: String,
    #[serde(default)]
    pub vendor: Option<String>,
    #[serde(default)]
    pub range_min: Option<f64>,
    #[serde(default)]
    pub range_max: Option<f64>,
    #[serde(default)]
    pub resolution: Option<f64>,
    #[serde(default)]
    pub min_rate_hz: Option<f64>,
    #[serde(default)]
    pub max_rate_hz: Option<f64>,
    /// Must be true for generated data.
    #[serde(default)]
    pub simulated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    Hello {
        version: u32,
        name: String,
        #[serde(default)]
        role: Role,
    },
    Register(Register),
    Data {
        sensor: String,
        /// CLOCK_BOOTTIME at acquisition; arrival time when absent.
        #[serde(default)]
        t_ns: Option<u64>,
        #[serde(default)]
        accuracy: Option<i8>,
        values: Vec<serde_json::Number>,
    },
    Health {
        sensor: String,
        status: Status,
        #[serde(default)]
        message: Option<String>,
    },
    Unregister {
        sensor: String,
    },
    Bye,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Welcome { version: u32 },
    Registered { sensor: String, sensor_id: u32 },
    /// Start or re-rate (`rate_hz` set) or stop (`null`) producing.
    Configure { sensor: String, rate_hz: Option<f64> },
    Error { message: String, fatal: bool },
    /// Consumers only: samples received from a paired device.
    Samples { device: DeviceId, stream: u32, seq: u64, t_ns: Vec<u64>, values: Vec<Vec<f64>> },
    /// Consumers only: this many batches were skipped because the consumer was slow.
    Dropped { batches: u64 },
}

/// Kind from its snake_case name.
pub fn parse_kind(s: &str) -> SensorKind {
    if s == "microphone" {
        // That kind means sound. Programs deliver single readings, e.g. a level.
        return SensorKind::Other(s.to_owned());
    }
    // The enum's own serde names are CamelCase; producers use snake_case.
    let camel: String = s
        .split('_')
        .map(|w| w.get(..1).map(|h| h.to_uppercase() + &w[1..]).unwrap_or_default())
        .collect();
    serde_json::from_value(serde_json::Value::String(camel)).unwrap_or_else(|_| SensorKind::Other(s.to_owned()))
}

impl Register {
    /// Descriptor without an id; the host assigns one.
    pub fn descriptor(&self) -> Result<SensorDescriptor, String> {
        let data_type = match self.data_type.as_str() {
            "f32" => DataType::F32,
            "f64" => DataType::F64,
            "i32" => DataType::I32,
            "i64" => DataType::I64,
            _ => return Err("data_type must be f32, f64, i32 or i64".into()),
        };
        if self.sensor.is_empty() || self.sensor.len() > 64 || self.sensor.chars().any(char::is_control) {
            return Err("sensor key must be 1 to 64 printable characters".into());
        }
        let d = SensorDescriptor {
            sensor_id: SensorId(1),
            kind: parse_kind(&self.kind),
            name: self.name.clone(),
            vendor: self.vendor.clone(),
            version: None,
            unit: self.unit.clone(),
            data_type,
            channels: self.channels.clone(),
            range_min: self.range_min,
            range_max: self.range_max,
            resolution: self.resolution,
            power_ma: None,
            rates: RateSupport { min_hz: self.min_rate_hz, max_hz: self.max_rate_hz, discrete_hz: vec![] },
            current_rate_hz: None,
            method: if self.simulated { AcquisitionMethod::Simulated } else { AcquisitionMethod::ExternalProducer },
            clock: ClockDomain::LinuxBoottime,
            availability: Availability::Available,
            error: None,
            simulated: self.simulated,
        };
        d.validate().map_err(|e| e.to_string())?;
        Ok(d)
    }
}

/// Exact conversion: a value that does not fit the declared type is an error.
pub(crate) fn convert(ty: DataType, channels: usize, v: &[serde_json::Number]) -> Result<SampleValues, String> {
    if v.len() != channels {
        return Err(format!("expected {channels} values, got {}", v.len()));
    }
    let int = |n: &serde_json::Number| n.as_i64().ok_or_else(|| format!("{n} is not a 64-bit integer"));
    let float = |n: &serde_json::Number| n.as_f64().ok_or_else(|| format!("{n} is not a number"));
    Ok(match ty {
        DataType::I64 => SampleValues::I64(v.iter().map(int).collect::<Result<_, _>>()?),
        DataType::I32 => SampleValues::I32(
            v.iter().map(|n| i32::try_from(int(n)?).map_err(|_| format!("{n} exceeds i32"))).collect::<Result<_, _>>()?,
        ),
        DataType::F64 => SampleValues::F64(v.iter().map(float).collect::<Result<_, _>>()?),
        DataType::F32 => SampleValues::F32(v.iter().map(|n| float(n).map(|f| f as f32)).collect::<Result<_, _>>()?),
        DataType::I16 => return Err("sound cannot be sent as single values".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kinds_and_values() {
        assert_eq!(parse_kind("temperature"), SensorKind::Temperature);
        assert_eq!(parse_kind("fan_speed"), SensorKind::FanSpeed);
        assert_eq!(parse_kind("co2"), SensorKind::Other("co2".into()));
        assert_eq!(parse_kind("microphone"), SensorKind::Other("microphone".into()));
        assert_eq!(parse_kind("é_x"), SensorKind::Other("é_x".into()));
        let n: Vec<serde_json::Number> = serde_json::from_str("[9007199254740993]").unwrap();
        assert_eq!(convert(DataType::I64, 1, &n).unwrap(), SampleValues::I64(vec![9007199254740993]));
        assert!(convert(DataType::I32, 1, &n).is_err());
        assert!(convert(DataType::F32, 2, &n).is_err());
    }
}
