//! Devices that print one reading per line on a serial port.

use super::descriptor;
use crate::{guard, SensorHub, Stop};
use sb_core::now_ns;
use sb_protocol::*;
use sb_sensor_bridge::Status;
use serde::Deserialize;
use std::io::{self, Read};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_LINE: usize = 1024;
/// Consecutive unreadable lines before the sensor counts as faulted.
const MAX_BAD: u32 = 20;

fn comma() -> char {
    ','
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UartConfig {
    pub name: String,
    #[serde(deserialize_with = "super::kind_from_text")]
    pub kind: SensorKind,
    pub unit: String,
    /// e.g. "/dev/ttyAMA0"
    pub device: String,
    pub baud: u32,
    /// One name per number on the line.
    pub channels: Vec<String>,
    #[serde(default = "comma")]
    pub separator: char,
    /// Only lines starting with this text count; it is removed first.
    #[serde(default)]
    pub prefix: String,
}

fn parse(c: &UartConfig, line: &str) -> Option<Result<SampleValues, ()>> {
    let line = line.trim().strip_prefix(c.prefix.as_str())?;
    let v: Option<Vec<f64>> = line.split(c.separator).map(|x| x.trim().parse().ok().filter(|v: &f64| v.is_finite())).collect();
    Some(v.filter(|v| v.len() == c.channels.len()).map(SampleValues::F64).ok_or(()))
}

pub fn spawn(hub: &Arc<SensorHub>, c: UartConfig, stop: &Stop) -> Result<(), String> {
    let ch: Vec<&str> = c.channels.iter().map(String::as_str).collect();
    let d = descriptor(c.kind.clone(), c.name.clone(), &c.unit, &ch, AcquisitionMethod::LinuxUart);
    let wanted = Arc::new(Mutex::new(false));
    let w = wanted.clone();
    let control = Arc::new(move |rate: Option<f64>| {
        *guard(&w) = rate.is_some();
        Ok(0.0) // the device sets the pace
    });
    let handle = hub.register(&format!("uart/{}/{}", c.device, c.name), d, control)?;
    let stop = stop.clone();
    let run = move || {
        let on = || *guard(&wanted) && !stop.load(Ordering::Relaxed);
        let session = || -> io::Result<()> {
            let mut port = serialport::new(&c.device, c.baud).timeout(Duration::from_millis(200)).open()?;
            let (mut line, mut buf) = (Vec::new(), [0u8; 256]);
            let mut synced = false; // the first line is usually cut off
            let mut bad = 0;
            handle.set_status(Status::Ok, None);
            while on() {
                let n = match port.read(&mut buf) {
                    Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                    Ok(n) => n,
                    Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => continue,
                    Err(e) => return Err(e),
                };
                let t = now_ns();
                for b in &buf[..n] {
                    if *b != b'\n' {
                        if line.len() < MAX_LINE {
                            line.push(*b);
                        }
                        continue;
                    }
                    let text = String::from_utf8_lossy(&line).into_owned();
                    line.clear();
                    if !std::mem::replace(&mut synced, true) {
                        continue;
                    }
                    match parse(&c, &text) {
                        None => {}
                        Some(Ok(v)) => {
                            if bad >= MAX_BAD {
                                handle.set_status(Status::Ok, None);
                            }
                            bad = 0;
                            handle.publish(t, ACCURACY_UNKNOWN, v).map_err(io::Error::other)?;
                        }
                        Some(Err(())) => {
                            bad += 1;
                            if bad == MAX_BAD {
                                handle.set_status(Status::Faulted, Some("lines do not match the configured format".into()));
                            }
                        }
                    }
                }
            }
            Ok(())
        };
        while !stop.load(Ordering::Relaxed) {
            if !on() {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            if let Err(e) = session() {
                log::warn!("uart {:?}: {e}", c.name);
                handle.set_status(Status::Faulted, Some(e.to_string()));
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    };
    std::thread::Builder::new().name("uart".into()).spawn(run).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn line_formats() {
        let mut c: UartConfig = toml::from_str("name='n'\nkind='current'\nunit='A'\ndevice='x'\nbaud=9600\nchannels=['a','b']\nprefix='$'").unwrap();
        assert_eq!(parse(&c, "$1.5, -2\r"), Some(Ok(SampleValues::F64(vec![1.5, -2.0]))));
        assert_eq!(parse(&c, "# hello"), None);
        for bad in ["$1", "$1,2,3", "$1,x", "$1,nan", "$"] {
            assert_eq!(parse(&c, bad), Some(Err(())), "{bad}");
        }
        (c.separator, c.prefix) = (';', String::new());
        assert_eq!(parse(&c, "1;2"), Some(Ok(SampleValues::F64(vec![1.0, 2.0]))));
    }
}
