//! Linux sensor sources. All use documented kernel interfaces; nothing is
//! assumed about what is wired to a bus: those details come from configuration.

pub mod field;
pub mod gpio;
pub mod hwmon;
pub mod i2c;
pub mod iio;
pub mod sim;
pub mod spi;
pub mod uart;

use sb_protocol::*;

/// Descriptor with everything unknown left unset.
pub(crate) fn descriptor(kind: SensorKind, name: impl Into<String>, unit: &str, channels: &[&str], method: AcquisitionMethod) -> SensorDescriptor {
    SensorDescriptor {
        sensor_id: SensorId(1),
        kind,
        name: name.into(),
        vendor: None,
        version: None,
        unit: unit.into(),
        data_type: DataType::F64,
        channels: channels.iter().map(|c| c.to_string()).collect(),
        range_min: None,
        range_max: None,
        resolution: None,
        power_ma: None,
        rates: RateSupport::default(),
        current_rate_hz: None,
        method,
        clock: ClockDomain::LinuxBoottime,
        availability: Availability::Available,
        error: None,
        simulated: method == AcquisitionMethod::Simulated,
    }
}

/// `temperature` in configuration files, as in the producer bridge.
pub(crate) fn kind_from_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<SensorKind, D::Error> {
    let s = <String as serde::Deserialize>::deserialize(d)?;
    Ok(sb_sensor_bridge::parse_kind(&s))
}

pub(crate) fn read_trimmed(p: &std::path::Path) -> std::io::Result<String> {
    Ok(std::fs::read_to_string(p)?.trim().to_owned())
}

pub(crate) fn read_number(p: &std::path::Path) -> std::io::Result<f64> {
    read_trimmed(p)?
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "not a number"))
}
