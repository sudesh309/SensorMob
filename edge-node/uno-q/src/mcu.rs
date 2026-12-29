//! Presents microcontroller sensors as sensors of this device.

use crate::router;
use sb_clock::ClockEstimator;
use sb_core::{now_ns, Node};
use sb_edge_common::{daemon::HealthProbe, SensorHandle, SensorHub, Stop};
use sb_mcu_bridge::{McuEvent, McuLink, McuSensorInfo, McuValues, Method};
use sb_protocol::*;
use sb_sensor_bridge::{parse_kind, Status};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::sync::Arc;
use std::time::Duration;

/// Router methods; the firmware uses the same names.
pub const FROM_MCU: &str = "sb_up";
pub const TO_MCU: &str = "sb_down";
const POLL: Duration = Duration::from_millis(20);
const RETRY: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Shared {
    up: AtomicBool,
    lost: AtomicU64,
    dropped: AtomicU64,
}

enum Input {
    Text(String, u64),
    Rate(u8, Option<f64>),
    Closed(std::io::Error),
}

/// Connect to the router at `socket` and keep reconnecting until `stop`.
pub fn start(socket: PathBuf, node: &Arc<Node>, hub: &Arc<SensorHub>, stop: &Stop) -> Result<HealthProbe, String> {
    let shared = Arc::new(Shared::default());
    let (tx, rx) = sync_channel(1024);
    let mut m = Mcu {
        node: node.clone(),
        hub: hub.clone(),
        stop: stop.clone(),
        shared: shared.clone(),
        tx,
        sensors: HashMap::new(),
        clock: ClockEstimator::new(ClockDomain::McuUptime),
        link: McuLink::new(),
    };
    let run = move || {
        let mut told = false;
        while !m.stop.load(Relaxed) {
            if let Err(e) = m.run(&socket, &rx) {
                if !std::mem::replace(&mut told, true) {
                    log::warn!("microcontroller bridge: {}: {e}; retrying", socket.display());
                }
            }
            told &= !m.shared.up.load(Relaxed);
            m.down();
            let mut left = RETRY;
            while !left.is_zero() && !m.stop.load(Relaxed) {
                std::thread::sleep(POLL);
                left = left.saturating_sub(POLL);
            }
        }
    };
    std::thread::Builder::new().name("mcu".into()).spawn(run).map_err(|e| e.to_string())?;
    Ok(Box::new(move |h| {
        h.mcu_link_up = Some(shared.up.load(Relaxed));
        for (n, what) in [(&shared.lost, "lost between the processors"), (&shared.dropped, "dropped by the microcontroller")] {
            let n = n.load(Relaxed);
            if n > 0 {
                h.warnings.push(format!("{n} microcontroller samples {what}"));
            }
        }
    }))
}

struct Mcu {
    node: Arc<Node>,
    hub: Arc<SensorHub>,
    stop: Stop,
    shared: Arc<Shared>,
    tx: SyncSender<Input>,
    sensors: HashMap<u8, SensorHandle>,
    clock: ClockEstimator,
    link: McuLink,
}

impl Mcu {
    fn run(&mut self, socket: &std::path::Path, rx: &Receiver<Input>) -> std::io::Result<()> {
        let (mut out, mut from) = router::connect(socket, FROM_MCU)?;
        while let Ok(i) = rx.try_recv() {
            // Rates must survive; text of an old connection must not.
            if let Input::Rate(s, r) = i {
                self.link.configure(s, r, now_ns());
            }
        }
        let tx = self.tx.clone();
        let reader = std::thread::Builder::new().name("mcu-read".into()).spawn(move || loop {
            let i = match from.next_text() {
                Ok(t) => Input::Text(t, now_ns()),
                Err(e) => Input::Closed(e),
            };
            let end = matches!(i, Input::Closed(_));
            if tx.send(i).is_err() || end {
                return;
            }
        })?;
        let result = self.serve(&mut out, rx);
        out.close();
        // Unblock the reader if the queue is full.
        while !reader.is_finished() {
            match rx.recv_timeout(POLL) {
                Ok(Input::Rate(s, r)) => self.link.configure(s, r, now_ns()),
                _ => continue,
            }
        }
        result
    }

    fn serve(&mut self, out: &mut router::Sender, rx: &Receiver<Input>) -> std::io::Result<()> {
        while !self.stop.load(Relaxed) {
            let events = match rx.recv_timeout(POLL) {
                Ok(Input::Text(t, at)) => self.link.on_text(&t, at).unwrap_or_else(|e| {
                    log::debug!("microcontroller frame rejected: {e}");
                    vec![]
                }),
                Ok(Input::Rate(s, r)) => {
                    self.link.configure(s, r, now_ns());
                    vec![]
                }
                Ok(Input::Closed(e)) => return Err(e),
                Err(RecvTimeoutError::Timeout) => vec![],
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            };
            events.into_iter().for_each(|e| self.handle(e));
            let events = self.link.poll(now_ns());
            events.into_iter().for_each(|e| self.handle(e));
            for t in self.link.take_output() {
                out.notify(TO_MCU, &t)?;
            }
        }
        Ok(())
    }

    fn down(&mut self) {
        self.shared.up.store(false, Relaxed);
        for s in self.sensors.values() {
            s.set_status(Status::Unavailable, Some("microcontroller does not answer".into()));
        }
    }

    fn handle(&mut self, e: McuEvent) {
        match e {
            McuEvent::Up { restarted } => {
                log::info!("microcontroller connected{}", if restarted { " after a restart" } else { "" });
                self.shared.up.store(true, Relaxed);
                self.clock = ClockEstimator::new(ClockDomain::McuUptime);
            }
            McuEvent::Down => {
                log::warn!("microcontroller stopped answering");
                self.down();
            }
            McuEvent::Sensor(i) => {
                let (tx, id, max) = (self.tx.clone(), i.id, i.max_rate_hz);
                let control = Arc::new(move |rate: Option<f64>| {
                    let rate = rate.map(|r| r.min(max));
                    tx.try_send(Input::Rate(id, rate)).map_err(|_| "microcontroller bridge is overloaded".to_owned())?;
                    Ok(rate.unwrap_or(0.0))
                });
                match self.hub.register(&format!("mcu/{}", i.id), descriptor(&i), control) {
                    Ok(h) => _ = self.sensors.insert(i.id, h),
                    Err(e) => log::error!("microcontroller sensor {:?}: {e}", i.name),
                }
            }
            McuEvent::Samples { missing, samples } => {
                self.shared.lost.fetch_add(missing as u64, Relaxed);
                for s in samples {
                    let Some(h) = self.sensors.get(&s.sensor) else { continue };
                    let v = match s.values {
                        McuValues::F32(v) => SampleValues::F32(v),
                        McuValues::I32(v) => SampleValues::I32(v),
                    };
                    // The original MCU timestamp, in the clock domain the
                    // descriptor declares.
                    if let Err(e) = h.publish(s.timestamp_us.saturating_mul(1000), ACCURACY_UNKNOWN, v) {
                        log::debug!("microcontroller sample: {e}");
                    }
                }
            }
            McuEvent::Fault { sensor, fault } => {
                if let Some(h) = self.sensors.get(&sensor) {
                    match fault {
                        sb_mcu_bridge::Fault::None => h.set_status(Status::Ok, None),
                        f => h.set_status(Status::Faulted, Some(format!("microcontroller reports {f:?}"))),
                    }
                }
            }
            McuEvent::Configured { sensor, .. } => {
                if let Some(h) = self.sensors.get(&sensor) {
                    log::debug!("microcontroller sensor {} configured", h.id());
                }
            }
            McuEvent::ConfigFailed { sensor, fault } => {
                if let Some(h) = self.sensors.get(&sensor) {
                    let why = fault.map_or("no answer".to_owned(), |f| format!("{f:?}"));
                    h.set_status(Status::Faulted, Some(format!("rate was not accepted: {why}")));
                }
            }
            McuEvent::Health(h) => self.shared.dropped.store(h.samples_dropped as u64, Relaxed),
            McuEvent::Clock { t1, t2, t3, t4 } => {
                self.clock.add(t1, t2, t3, t4);
                if let Some(e) = self.clock.estimate(t4) {
                    // Estimator: mcu = linux + offset. Published the other way
                    // round. MCU time has microsecond resolution.
                    self.node.publish_clock_relation(ClockDomain::McuUptime, -e.offset_ns, e.uncertainty_ns + 1000);
                }
            }
        }
    }
}

fn descriptor(i: &McuSensorInfo) -> SensorDescriptor {
    let channels = match i.channels {
        1 => vec!["value".to_owned()],
        3 => ["x", "y", "z"].map(str::to_owned).to_vec(),
        n => (0..n).map(|c| format!("ch{c}")).collect(),
    };
    let f = |v: Option<f32>| v.map(f64::from);
    SensorDescriptor {
        sensor_id: SensorId(1),
        kind: parse_kind(&i.kind),
        name: i.name.clone(),
        vendor: None,
        version: None,
        unit: i.unit.clone(),
        data_type: if i.float { DataType::F32 } else { DataType::I32 },
        channels,
        range_min: f(i.range_min),
        range_max: f(i.range_max),
        resolution: f(i.resolution),
        power_ma: None,
        rates: RateSupport { max_hz: Some(i.max_rate_hz), ..Default::default() },
        current_rate_hz: None,
        method: match i.method {
            Method::Adc => AcquisitionMethod::McuAdc,
            Method::Gpio => AcquisitionMethod::McuGpio,
            Method::I2c => AcquisitionMethod::McuI2c,
            Method::Spi => AcquisitionMethod::McuSpi,
            Method::Simulated => AcquisitionMethod::Simulated,
        },
        clock: ClockDomain::McuUptime,
        availability: Availability::Available,
        error: None,
        simulated: i.method == Method::Simulated,
    }
}
