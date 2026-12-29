use crate::{guard, SensorHub, Stop};
use sb_core::now_ns;
use sb_protocol::{SampleValues, SensorDescriptor, ACCURACY_UNKNOWN};
use sb_sensor_bridge::Status;
use std::io;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// A sensor that is read on request.
pub trait PolledSensor: Send {
    /// Acquire the device. Called before the first read and after a fault.
    fn open(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn read(&mut self) -> io::Result<SampleValues>;
    /// Release the device while nobody needs it.
    fn close(&mut self) {}
}

const FAULT_AFTER: u32 = 3;
const RETRY_MIN: Duration = Duration::from_millis(500);
const RETRY_MAX: Duration = Duration::from_secs(10);
const IDLE_CHECK: Duration = Duration::from_millis(500);

/// Register `sensor` and poll it on its own thread while there is demand.
pub fn spawn_polled(hub: &Arc<SensorHub>, key: &str, d: SensorDescriptor, mut sensor: Box<dyn PolledSensor>, stop: &Stop) -> Result<(), String> {
    let wish = Arc::new((Mutex::new(None::<f64>), Condvar::new()));
    let (w, rates) = (wish.clone(), d.rates.clone());
    let handle = hub.register(
        key,
        d,
        Arc::new(move |rate| {
            let rate = rate.map(|r| rates.clamp(r));
            *guard(&w.0) = rate;
            w.1.notify_all();
            Ok(rate.unwrap_or(0.0))
        }),
    )?;
    let (stop, key) = (stop.clone(), key.to_owned());
    let run = move || {
        let mut next = Instant::now();
        let (mut open, mut failures, mut faulted, mut retry) = (false, 0, false, RETRY_MIN);
        while !stop.load(Ordering::Relaxed) {
            let mut g = guard(&wish.0);
            let rate = loop {
                if stop.load(Ordering::Relaxed) {
                    break None;
                }
                let wait = match *g {
                    None if open => break None,
                    None => IDLE_CHECK,
                    Some(rate) => match next.saturating_duration_since(Instant::now()) {
                        Duration::ZERO => break Some(rate),
                        d => d.min(IDLE_CHECK),
                    },
                };
                let before = *g;
                g = wish.1.wait_timeout(g, wait).unwrap_or_else(|e| e.into_inner()).0;
                if *g != before && !faulted {
                    next = Instant::now(); // apply a new rate at once
                }
            };
            drop(g);
            let Some(rate) = rate else {
                if std::mem::take(&mut open) {
                    sensor.close();
                }
                continue;
            };
            let result = if open { Ok(()) } else { sensor.open() }.and_then(|()| {
                open = true;
                let t0 = now_ns();
                let v = sensor.read()?;
                Ok((t0 + (now_ns() - t0) / 2, v))
            });
            let now = Instant::now();
            match result {
                Ok((t, v)) => {
                    failures = 0;
                    retry = RETRY_MIN;
                    if std::mem::take(&mut faulted) {
                        log::info!("{key}: working again");
                        handle.set_status(Status::Ok, None);
                    }
                    if let Err(e) = handle.publish(t, ACCURACY_UNKNOWN, v) {
                        log::warn!("{key}: {e}");
                    }
                    // Keep the average rate, but skip slots that were missed.
                    next = (next + Duration::from_secs_f64(1.0 / rate)).max(now);
                }
                Err(e) => {
                    failures += 1;
                    if !faulted && failures < FAULT_AFTER {
                        log::warn!("{key}: {e}");
                        next = now + Duration::from_secs_f64(1.0 / rate).min(RETRY_MIN);
                        continue;
                    }
                    if !std::mem::replace(&mut faulted, true) {
                        log::error!("{key}: faulted: {e}");
                        handle.set_status(Status::Faulted, Some(e.to_string()));
                    }
                    sensor.close();
                    open = false;
                    next = now + retry;
                    retry = (retry * 2).min(RETRY_MAX);
                }
            }
        }
    };
    std::thread::Builder::new().name("sensor-poll".into()).spawn(run).map_err(|e| e.to_string())?;
    Ok(())
}
