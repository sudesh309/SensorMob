//! Values the kernel reports in /sys/class/hwmon and, where no hwmon driver
//! exposes them, /sys/class/thermal. Scaling follows the kernel's
//! Documentation/hwmon/sysfs-interface.rst.

use super::{descriptor, read_number, read_trimmed};
use crate::PolledSensor;
use sb_protocol::*;
use std::io;
use std::path::{Path, PathBuf};

pub struct SysfsValue {
    path: PathBuf,
    scale: f64,
}

impl PolledSensor for SysfsValue {
    fn read(&mut self) -> io::Result<SampleValues> {
        Ok(SampleValues::F64(vec![read_number(&self.path)? * self.scale]))
    }
}

/// (file prefix, kind, unit, scale)
const TYPES: &[(&str, SensorKind, &str, f64)] = &[
    ("temp", SensorKind::Temperature, "degC", 1e-3),
    ("in", SensorKind::Voltage, "V", 1e-3),
    ("curr", SensorKind::Current, "A", 1e-3),
    ("power", SensorKind::Power, "W", 1e-6),
    ("fan", SensorKind::FanSpeed, "RPM", 1.0),
    ("humidity", SensorKind::Humidity, "%", 1e-3),
    ("freq", SensorKind::Frequency, "Hz", 1.0),
];

pub type Found = Vec<(String, SensorDescriptor, SysfsValue)>;

/// `sys` is "/sys" except in tests.
pub fn discover(sys: &Path) -> Found {
    let mut out = vec![];
    let mut chips = vec![];
    for dir in entries(&sys.join("class/hwmon")) {
        let Ok(chip) = read_trimmed(&dir.join("name")) else { continue };
        // hwmonN numbers change between boots; the parent device does not.
        let parent = std::fs::canonicalize(dir.join("device")).ok();
        let place = parent.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        chips.push(chip.clone());
        for file in entries(&dir) {
            let Some(stem) = file.file_name().and_then(|f| f.to_str()).and_then(|f| f.strip_suffix("_input")) else { continue };
            let word = stem.trim_end_matches(|c: char| c.is_ascii_digit());
            let Some((_, kind, unit, scale)) = TYPES.iter().find(|t| t.0 == word && word.len() < stem.len()) else { continue };
            let label = read_trimmed(&dir.join(format!("{stem}_label"))).ok().filter(|l| !l.is_empty());
            let name = format!("{chip} {}", label.as_deref().unwrap_or(stem));
            out.push(sensor(format!("hwmon/{chip}@{place}/{stem}"), kind, name, unit, file.clone(), *scale));
        }
    }
    for dir in entries(&sys.join("class/thermal")) {
        let Ok(zone) = read_trimmed(&dir.join("type")) else { continue };
        let is_zone = dir.file_name().is_some_and(|n| n.to_string_lossy().starts_with("thermal_zone"));
        // The thermal core mirrors zones into hwmon with '-' replaced by '_'.
        if is_zone && !chips.contains(&zone.replace('-', "_")) {
            out.push(sensor(format!("thermal/{zone}"), &SensorKind::Temperature, zone, "degC", dir.join("temp"), 1e-3));
        }
    }
    out
}

fn sensor(key: String, kind: &SensorKind, name: String, unit: &str, path: PathBuf, scale: f64) -> (String, SensorDescriptor, SysfsValue) {
    let mut d = descriptor(kind.clone(), name, unit, &["value"], AcquisitionMethod::LinuxHwmon);
    // A polling limit of this program; the chips update at their own pace.
    d.rates.max_hz = Some(10.0);
    (key, d, SysfsValue { path, scale })
}

pub(super) fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}
