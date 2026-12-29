use crate::frame::{decode_samples, Cursor, FLAG_ACK};
use crate::{Fault, Frame, FrameError, McuSample, McuSensorInfo, Type};
use std::collections::BTreeMap;

const LINK_TIMEOUT_NS: u64 = 3_000_000_000;
const RETRY_NS: u64 = 250_000_000;
const RETRIES: u32 = 5;
const TIME_EVERY_NS: u64 = 1_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct McuHealth {
    pub uptime_us: u64,
    pub samples_dropped: u32,
    pub frames_rejected: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum McuEvent {
    /// Link established; `restarted` when the MCU has rebooted since last time.
    Up { restarted: bool },
    Down,
    Sensor(McuSensorInfo),
    /// `missing` samples of this sensor were lost since the previous delivery.
    /// Losses before the first delivery only show in [`McuHealth`].
    Samples { missing: u32, samples: Vec<McuSample> },
    Fault { sensor: u8, fault: Fault },
    Configured { sensor: u8, rate_hz: f64 },
    ConfigFailed { sensor: u8, fault: Option<Fault> },
    Health(McuHealth),
    /// One clock exchange, all in ns: local send, MCU receive, MCU send, local receive.
    Clock { t1: u64, t2: u64, t3: u64, t4: u64 },
}

struct PendingConfig {
    seq: u16,
    rate_mhz: u32,
    sent_ns: u64,
    tries: u32,
}

/// Protocol state for one MCU. Times are the caller's monotonic clock in ns.
#[derive(Default)]
pub struct McuLink {
    up: bool,
    /// Latest MCU uptime and when it was heard, to recognize resets.
    uptime: Option<(u64, u64)>,
    seq: u16,
    last_rx: u64,
    last_time: u64,
    next_sample: BTreeMap<u8, u32>,
    /// Rates to restore whenever the MCU (re)appears.
    desired: BTreeMap<u8, u32>,
    pending: BTreeMap<u8, PendingConfig>,
    rejected: u64,
    out: Vec<String>,
}

impl McuLink {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn is_up(&self) -> bool {
        self.up
    }
    pub fn rejected_frames(&self) -> u64 {
        self.rejected
    }

    /// Frames to transmit, in order.
    pub fn take_output(&mut self) -> Vec<String> {
        std::mem::take(&mut self.out)
    }

    fn send(&mut self, kind: Type, flags: u8, payload: &[u8]) -> u16 {
        let s = self.seq;
        self.seq = self.seq.wrapping_add(1);
        self.out.push(Frame::encode(kind, s, flags, payload));
        s
    }

    /// Set a sensor rate; `None` stops it. Completion arrives as an event.
    pub fn configure(&mut self, sensor: u8, rate_hz: Option<f64>, now: u64) {
        let mhz = rate_hz.map_or(0, |r| (r * 1000.0).round().clamp(1.0, u32::MAX as f64) as u32);
        self.desired.insert(sensor, mhz);
        if self.up {
            self.send_config(sensor, mhz, now, 1);
        }
    }

    fn send_config(&mut self, sensor: u8, rate_mhz: u32, now: u64, tries: u32) {
        let mut p = vec![sensor];
        p.extend_from_slice(&rate_mhz.to_le_bytes());
        let seq = self.send(Type::Config, FLAG_ACK, &p);
        self.pending.insert(sensor, PendingConfig { seq, rate_mhz, sent_ns: now, tries });
    }

    pub fn on_text(&mut self, text: &str, now: u64) -> Result<Vec<McuEvent>, FrameError> {
        let r = Frame::decode(text).and_then(|f| self.on_frame(f, now));
        if r.is_err() {
            self.rejected += 1;
        }
        r
    }

    fn on_frame(&mut self, f: Frame, now: u64) -> Result<Vec<McuEvent>, FrameError> {
        self.last_rx = now;
        let mut c = Cursor(&f.payload);
        let mut ev = Vec::new();
        let Some(kind) = f.kind else { return Ok(ev) };
        if !self.up && kind != Type::Hello {
            // The MCU believes in a link we have no state for (service
            // restart). An empty welcome asks for a hello.
            self.send(Type::Welcome, 0, &[]);
            return Ok(ev);
        }
        match kind {
            Type::Hello => {
                let uptime = c.u64()?;
                c.u8()?;
                c.end()?;
                // Without a reset the uptime advanced as much as our clock,
                // give or take a second and 1 % for an imprecise oscillator.
                let restarted = self.uptime.is_some_and(|(up, at)| {
                    let passed = now.saturating_sub(at) / 1000;
                    uptime < up || uptime - up + passed / 100 + 1_000_000 < passed
                });
                self.uptime = Some((uptime, now));
                if self.up {
                    ev.push(McuEvent::Down);
                }
                self.up = true;
                self.last_time = 0;
                if restarted {
                    self.next_sample.clear();
                }
                self.pending.clear();
                self.send(Type::Welcome, 0, &uptime.to_le_bytes());
                ev.push(McuEvent::Up { restarted });
            }
            Type::SensorInfo => {
                let s = McuSensorInfo::decode(&f.payload)?;
                self.send(Type::Ack, 0, &f.seq.to_le_bytes());
                if let Some(r) = self.desired.get(&s.id).copied().filter(|r| *r > 0) {
                    self.send_config(s.id, r, now, 1);
                }
                ev.push(McuEvent::Sensor(s));
            }
            Type::Samples => {
                let samples = decode_samples(&f.payload)?;
                let first = &samples[0];
                let next = self.next_sample.entry(first.sensor).or_insert(first.sequence);
                let missing = first.sequence.wrapping_sub(*next);
                if missing > u32::MAX / 2 {
                    return Ok(ev); // duplicate of something already delivered
                }
                *next = first.sequence.wrapping_add(samples.len() as u32);
                ev.push(McuEvent::Samples { missing, samples });
            }
            Type::Health => {
                let h = McuHealth { uptime_us: c.u64()?, samples_dropped: c.u32()?, frames_rejected: c.u32()? };
                c.end()?;
                self.uptime = Some((h.uptime_us, now));
                ev.push(McuEvent::Health(h));
            }
            Type::Fault => {
                let (sensor, code) = (c.u8()?, c.u8()?);
                c.end()?;
                ev.push(McuEvent::Fault { sensor, fault: Fault::from_code(code) });
            }
            Type::TimeResponse => {
                let (t1, t2, t3) = (c.u64()?, c.u64()?, c.u64()?);
                c.end()?;
                let ns = |us: u64| us.saturating_mul(1000);
                ev.push(McuEvent::Clock { t1, t2: ns(t2), t3: ns(t3), t4: now });
            }
            Type::Ack | Type::Nack => {
                let seq = c.u16()?;
                let fault = if kind == Type::Nack { Some(Fault::from_code(c.u8()?)) } else { None };
                c.end()?;
                let hit = self.pending.iter().find(|(_, p)| p.seq == seq).map(|(k, _)| *k);
                if let Some(sensor) = hit {
                    let p = self.pending.remove(&sensor).expect("present");
                    ev.push(match fault {
                        None => McuEvent::Configured { sensor, rate_hz: p.rate_mhz as f64 / 1000.0 },
                        Some(_) => McuEvent::ConfigFailed { sensor, fault },
                    });
                }
            }
            Type::Welcome | Type::Config | Type::TimeRequest => return Err(FrameError::Payload),
        }
        Ok(ev)
    }

    /// Call every 50 ms or so.
    pub fn poll(&mut self, now: u64) -> Vec<McuEvent> {
        let mut ev = Vec::new();
        if !self.up {
            return ev;
        }
        if now.saturating_sub(self.last_rx) > LINK_TIMEOUT_NS {
            self.up = false;
            self.pending.clear();
            return vec![McuEvent::Down];
        }
        if self.last_time == 0 || now.saturating_sub(self.last_time) >= TIME_EVERY_NS {
            self.last_time = now;
            self.send(Type::TimeRequest, 0, &now.to_le_bytes());
        }
        let late: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, p)| now.saturating_sub(p.sent_ns) >= RETRY_NS)
            .map(|(k, p)| (*k, p.rate_mhz, p.tries))
            .collect();
        for (sensor, mhz, tries) in late {
            if tries >= RETRIES {
                self.pending.remove(&sensor);
                ev.push(McuEvent::ConfigFailed { sensor, fault: None });
            } else {
                self.send_config(sensor, mhz, now, tries + 1);
            }
        }
        ev
    }
}
