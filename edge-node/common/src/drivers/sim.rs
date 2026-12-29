//! Generated data for tests and demonstrations. Only added on explicit
//! request and always marked as simulated, on the wire and in recordings.

use super::descriptor;
use crate::PolledSensor;
use sb_core::now_ns;
use sb_protocol::*;
use std::io;

pub struct Wave(usize);

impl PolledSensor for Wave {
    fn read(&mut self) -> io::Result<SampleValues> {
        let t = now_ns() as f64 * 1e-9;
        Ok(SampleValues::F64((0..self.0).map(|i| (t + i as f64).sin()).collect()))
    }
}

pub fn sensors() -> Vec<(String, SensorDescriptor, Wave)> {
    [("Simulated temperature", SensorKind::Temperature, "degC", &["value"][..]), ("Simulated accelerometer", SensorKind::Accelerometer, "m/s^2", &["x", "y", "z"])]
        .into_iter()
        .map(|(name, kind, unit, ch)| {
            let mut d = descriptor(kind, name, unit, ch, AcquisitionMethod::Simulated);
            d.rates = RateSupport::range(0.1, 1000.0);
            (format!("sim/{name}"), d, Wave(ch.len()))
        })
        .collect()
}
