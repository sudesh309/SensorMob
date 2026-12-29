//! Digital inputs through the GPIO character device (uAPI v2). Edges carry
//! kernel timestamps.

use super::descriptor;
use crate::{guard, SensorHub, Stop};
use gpiocdev::line::{Bias, EdgeDetection, EdgeKind, Value};
use sb_core::now_ns;
use sb_protocol::*;
use sb_sensor_bridge::Status;
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pull {
    Up,
    Down,
    Off,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpioConfig {
    pub name: String,
    /// e.g. "/dev/gpiochip0"
    pub chip: PathBuf,
    /// Line offset on that chip, not a header pin number.
    pub line: u32,
    #[serde(default)]
    pub active_low: bool,
    /// Default: leave the hardware setting untouched.
    #[serde(default)]
    pub pull: Option<Pull>,
    #[serde(default)]
    pub debounce_us: u64,
}

/// Kernel edge timestamps use CLOCK_MONOTONIC; ours is CLOCK_BOOTTIME. The two
/// differ only by time spent in suspend, so the current offset is exact unless
/// the system slept between the edge and this call.
fn monotonic_to_boottime(t: u64) -> u64 {
    let m = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    let offset = now_ns().saturating_sub(m.tv_sec as u64 * 1_000_000_000 + m.tv_nsec as u64);
    t + offset
}

pub fn spawn(hub: &Arc<SensorHub>, c: GpioConfig, stop: &Stop) -> Result<(), String> {
    let mut d = descriptor(SensorKind::DigitalInput, c.name.clone(), "", &["level"], AcquisitionMethod::LinuxGpio);
    d.data_type = DataType::I32;
    (d.range_min, d.range_max, d.resolution) = (Some(0.0), Some(1.0), Some(1.0));
    let wanted = Arc::new(Mutex::new(false));
    let w = wanted.clone();
    let control = Arc::new(move |rate: Option<f64>| {
        *guard(&w) = rate.is_some();
        Ok(0.0) // event driven
    });
    let handle = hub.register(&format!("gpio/{}/{}", c.chip.display(), c.line), d, control)?;
    let stop = stop.clone();
    let run = move || {
        let mut faulted = false;
        let on = || *guard(&wanted) && !stop.load(Ordering::Relaxed);
        while !stop.load(Ordering::Relaxed) {
            if !on() {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            let session = || -> Result<(), String> {
                let e = |e: gpiocdev::Error| e.to_string();
                let mut b = gpiocdev::Request::builder();
                b.on_chip(&c.chip).with_consumer("sensbridge").with_line(c.line).as_input();
                if c.active_low {
                    b.as_active_low();
                }
                match c.pull {
                    Some(Pull::Up) => _ = b.with_bias(Bias::PullUp),
                    Some(Pull::Down) => _ = b.with_bias(Bias::PullDown),
                    Some(Pull::Off) => _ = b.with_bias(Bias::Disabled),
                    None => {}
                }
                if c.debounce_us > 0 {
                    b.with_debounce_period(Duration::from_micros(c.debounce_us));
                }
                let r = b.with_edge_detection(EdgeDetection::BothEdges).request().map_err(e)?;
                handle.set_status(Status::Ok, None);
                let level = |v: bool| SampleValues::I32(vec![v as i32]);
                handle.publish(now_ns(), ACCURACY_UNKNOWN, level(r.value(c.line).map_err(e)? == Value::Active))?;
                let mut last = 0;
                while on() {
                    if r.wait_edge_event(Duration::from_millis(200)).map_err(e)? {
                        let ev = r.read_edge_event().map_err(e)?;
                        if last != 0 && ev.line_seqno != last + 1 {
                            log::warn!("gpio {:?}: the kernel dropped {} edges", c.name, ev.line_seqno.wrapping_sub(last + 1));
                        }
                        last = ev.line_seqno;
                        handle.publish(monotonic_to_boottime(ev.timestamp_ns), ACCURACY_UNKNOWN, level(ev.kind == EdgeKind::Rising))?;
                    }
                }
                Ok(())
            };
            match session() {
                Ok(()) => faulted = false,
                Err(e) => {
                    if !std::mem::replace(&mut faulted, true) {
                        log::error!("gpio {:?}: {e}", c.name);
                    }
                    handle.set_status(Status::Faulted, Some(e));
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        }
    };
    std::thread::Builder::new().name("gpio".into()).spawn(run).map_err(|e| e.to_string())?;
    Ok(())
}
