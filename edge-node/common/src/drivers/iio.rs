//! Industrial I/O devices read through sysfs (no triggered buffers). Units
//! follow the kernel's Documentation/ABI/testing/sysfs-bus-iio.

use super::hwmon::entries;
use super::{descriptor, read_number, read_trimmed};
use crate::PolledSensor;
use sb_protocol::*;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

struct Channel {
    path: PathBuf,
    offset: f64,
    scale: f64,
}

pub struct IioSensor(Vec<Channel>);

impl PolledSensor for IioSensor {
    fn read(&mut self) -> io::Result<SampleValues> {
        let v = self.0.iter().map(|c| Ok((read_number(&c.path)? + c.offset) * c.scale)).collect::<io::Result<_>>()?;
        Ok(SampleValues::F64(v))
    }
}

/// (channel type, kind, unit, factor from the ABI unit to ours)
const TYPES: &[(&str, SensorKind, &str, f64)] = &[
    ("accel", SensorKind::Accelerometer, "m/s^2", 1.0),
    ("anglvel", SensorKind::Gyroscope, "rad/s", 1.0),
    ("magn", SensorKind::Magnetometer, "uT", 100.0), // gauss
    ("temp", SensorKind::Temperature, "degC", 1e-3),
    ("pressure", SensorKind::Pressure, "hPa", 10.0), // kilopascal
    ("humidityrelative", SensorKind::Humidity, "%", 1e-3),
    ("illuminance", SensorKind::AmbientLight, "lx", 1.0),
    ("voltage", SensorKind::Voltage, "V", 1e-3),
    ("current", SensorKind::Current, "A", 1e-3),
    ("power", SensorKind::Power, "W", 1e-3),
];

/// `sys` is "/sys" except in tests.
pub fn discover(sys: &Path) -> Vec<(String, SensorDescriptor, IioSensor)> {
    let mut out = vec![];
    for dir in entries(&sys.join("bus/iio/devices")) {
        let Ok(chip) = read_trimmed(&dir.join("name")) else { continue };
        let real = std::fs::canonicalize(&dir).ok();
        // iio:deviceN numbers change between boots; the parent device does not.
        let place = real.as_deref().and_then(Path::parent).and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // Axes of one quantity form one sensor.
        let mut groups: BTreeMap<String, BTreeMap<String, (PathBuf, bool)>> = BTreeMap::new();
        for f in entries(&dir) {
            let Some(n) = f.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix("in_")) else { continue };
            let Some((chan, raw)) = n.strip_suffix("_raw").map(|c| (c, true)).or_else(|| n.strip_suffix("_input").map(|c| (c, false))) else { continue };
            let (group, axis) = match chan.rsplit_once('_') {
                Some((g, a @ ("x" | "y" | "z"))) => (g, a),
                Some(_) => continue, // derived or modified channel we cannot name
                None => (chan, "value"),
            };
            // Prefer the processed value when the driver offers both.
            let slot = groups.entry(group.to_owned()).or_default().entry(axis.to_owned()).or_insert((f.clone(), raw));
            if !raw {
                *slot = (f, raw);
            }
        }
        for (group, axes) in groups {
            let word: String = group.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
            let Some((_, kind, unit, factor)) = TYPES.iter().find(|t| t.0 == word) else {
                log::debug!("iio {chip}: channel {group} is not supported");
                continue;
            };
            let mut scaled = true;
            let channels: Vec<_> = axes
                .iter()
                .map(|(axis, (path, raw))| {
                    let get = |what: &str| {
                        [format!("in_{group}_{axis}_{what}"), format!("in_{group}_{what}"), format!("in_{word}_{what}")]
                            .iter()
                            .find_map(|f| read_number(&dir.join(f)).ok())
                    };
                    if !raw {
                        return Channel { path: path.clone(), offset: 0.0, scale: *factor };
                    }
                    let scale = get("scale");
                    scaled &= scale.is_some();
                    Channel { path: path.clone(), offset: get("offset").unwrap_or(0.0), scale: scale.map_or(1.0, |s| s * factor) }
                })
                .collect();
            // Without a scale the driver only provides counts; do not invent a unit.
            let (kind, unit) = if scaled { (kind.clone(), *unit) } else { (SensorKind::AnalogInput, "count") };
            let names: Vec<&str> = axes.keys().map(String::as_str).collect();
            let mut d = descriptor(kind, format!("{chip} {group}"), unit, &names, AcquisitionMethod::LinuxIio);
            d.rates.max_hz = Some(100.0); // sysfs polling limit of this program
            out.push((format!("iio/{chip}@{place}/{group}"), d, IioSensor(channels)));
        }
    }
    out
}
