//! Runs the Linux implementation against the *actual firmware C code*,
//! compiled for the host. Simulated board; no hardware involved.

use proptest::prelude::*;
use sb_mcu_bridge::*;
use sb_mcu_sim::{firmware_crc32, SimMcu};

struct Rig {
    mcu: SimMcu,
    link: McuLink,
    events: Vec<McuEvent>,
    /// Drops MCU->MPU frame number n when it returns true.
    lose: fn(u32) -> bool,
    n: u32,
    /// Linux time minus microcontroller time.
    offset: u64,
}

const OFFSET_NS: u64 = 5_000_000_000;

impl Rig {
    fn new() -> Self {
        Self { mcu: SimMcu::new(), link: McuLink::new(), events: vec![], lose: |_| false, n: 0, offset: OFFSET_NS }
    }
    fn now(&self) -> u64 {
        self.mcu.now_us() * 1000 + self.offset
    }
    fn step(&mut self, us: u64) {
        self.mcu.advance(us);
        self.exchange();
        let e = self.link.poll(self.now());
        self.events.extend(e);
        self.exchange();
    }
    fn exchange(&mut self) {
        loop {
            let mut idle = true;
            while let Some(t) = self.mcu.take() {
                assert!(t.len() + 16 <= 256, "must fit one router message");
                idle = false;
                self.n += 1;
                if !(self.lose)(self.n) {
                    let e = self.link.on_text(&t, self.now()).unwrap();
                    self.events.extend(e);
                }
            }
            for t in self.link.take_output() {
                idle = false;
                self.mcu.receive(&t);
            }
            if idle {
                return;
            }
        }
    }
    fn run_ms(&mut self, ms: u32) {
        (0..ms).for_each(|_| self.step(1000));
    }
    fn sensors(&self) -> Vec<u8> {
        self.events.iter().filter_map(|e| if let McuEvent::Sensor(s) = e { Some(s.id) } else { None }).collect()
    }
    fn samples(&self) -> (Vec<McuSample>, u32) {
        let mut v = vec![];
        let mut lost = 0;
        for e in &self.events {
            if let McuEvent::Samples { missing, samples } = e {
                lost += missing;
                v.extend(samples.iter().cloned());
            }
        }
        (v, lost)
    }
}

#[test]
fn announces_configures_and_streams() {
    let mut r = Rig::new();
    r.run_ms(20);
    assert!(r.link.is_up() && r.mcu.linked());
    assert_eq!(r.events[0], McuEvent::Up { restarted: false });
    assert_eq!(r.sensors(), [1, 2]);
    let McuEvent::Sensor(imu) = r.events.iter().rfind(|e| matches!(e, McuEvent::Sensor(_))).unwrap() else { unreachable!() };
    assert_eq!((imu.range_min, imu.channels, imu.method, imu.max_rate_hz), (None, 3, Method::Simulated, 500.0));
    r.link.configure(2, Some(250.0), r.now());
    r.step(1000);
    assert_eq!(r.mcu.rate_mhz(2), 250_000);
    assert!(r.events.contains(&McuEvent::Configured { sensor: 2, rate_hz: 250.0 }));
    let mut want = vec![];
    for i in 0..500 {
        r.mcu.publish_imu([i, -i, i32::MIN]);
        want.push((r.mcu.now_us(), McuValues::I32(vec![i, -i, i32::MIN])));
        r.step(1000);
    }
    r.run_ms(20);
    let (got, lost) = r.samples();
    assert_eq!(lost, 0);
    assert_eq!(got.into_iter().map(|s| (s.timestamp_us, s.values)).collect::<Vec<_>>(), want);
}

#[test]
fn clock_exchange_recovers_the_offset() {
    let mut r = Rig::new();
    r.run_ms(50);
    let Some(McuEvent::Clock { t1, t2, t3, t4 }) = r.events.iter().find(|e| matches!(e, McuEvent::Clock { .. })) else { panic!() };
    assert_eq!(((t2 + t3) as i64 - (t1 + t4) as i64) / 2, -(OFFSET_NS as i64));
}

#[test]
fn lost_frames_are_counted_and_announcements_retried() {
    let mut r = Rig::new();
    r.lose = |n| n % 3 == 0;
    r.run_ms(3000);
    let mut s = r.sensors();
    s.sort();
    s.dedup();
    assert_eq!(s, [1, 2]);
    r.events.clear();
    for i in 0..2000 {
        r.mcu.publish_volts(i as f32);
        r.step(1000);
    }
    r.lose = |_| false;
    r.mcu.publish_volts(2000.0);
    r.run_ms(20);
    let (got, lost) = r.samples();
    assert!(lost > 0);
    let span = got.last().unwrap().sequence - got[0].sequence + 1;
    assert_eq!(got.len() as u32 + lost, span, "every loss is accounted for");
    for s in got {
        assert_eq!(s.values, McuValues::F32(vec![s.sequence as f32]));
    }
}

/// Bytes that arduino-router and the serial line carry for one text frame.
fn wire(text: &str) -> usize {
    text.len() + 11
}

#[test]
fn readings_are_grouped_to_fit_the_line() {
    const LINE: u32 = 11_520; // 115200 baud
    for (adc, imu, waits_ms) in [(50, 0, 10), (500, 0, 25), (500, 100, 130)] {
        let mut r = Rig::new();
        r.mcu.line(LINE);
        r.run_ms(20);
        r.link.configure(1, Some(f64::from(adc)), r.now());
        r.link.configure(2, (imu > 0).then_some(f64::from(imu)), r.now());
        r.run_ms(50);
        r.events.clear();
        let (mut bytes, mut worst) = (0, 0);
        for ms in 0..2000 {
            r.mcu.advance(1000);
            if ms % (1000 / adc) == 0 {
                r.mcu.publish_volts(1.0);
            }
            if imu > 0 && ms % (1000 / imu) == 0 {
                r.mcu.publish_imu([1, 2, 3]);
            }
            let now = r.now();
            r.events.extend(r.link.poll(now));
            r.link.take_output().iter().for_each(|t| r.mcu.receive(t));
            while let Some(t) = r.mcu.take() {
                bytes += wire(&t);
                for e in r.link.on_text(&t, now).unwrap() {
                    if let McuEvent::Samples { missing, samples } = &e {
                        assert_eq!(*missing, 0);
                        worst = worst.max(r.mcu.now_us() - samples[0].timestamp_us);
                    }
                    r.events.push(e);
                }
            }
        }
        assert!(bytes / 2 < LINE as usize, "{adc}+{imu} Hz need {} bytes/s", bytes / 2);
        assert!(worst <= waits_ms * 1000 + 2000, "{adc}+{imu} Hz waited {worst} us");
        let sent = r.samples().0.len() as i32;
        assert!((sent - 2 * (adc + imu)).abs() < 80, "{sent} samples");
    }
}

#[test]
fn mcu_reboot_restores_configuration() {
    let mut r = Rig::new();
    r.run_ms(20);
    r.link.configure(1, Some(10.0), r.now());
    r.run_ms(5);
    // Once right after boot, once long after: uptime alone would look newer.
    for off_ms in [0, 60_000] {
        r.events.clear();
        r.mcu.publish_volts(0.0);
        r.run_ms(20);
        r.offset = r.now() + off_ms * 1_000_000;
        r.mcu = SimMcu::new();
        if off_ms > 0 {
            r.offset -= 40_000_000_000;
            (0..40).for_each(|_| r.mcu.advance(1_000_000));
            while r.mcu.take().is_some() {}
        }
        r.run_ms(600);
        assert!(r.events.contains(&McuEvent::Up { restarted: true }));
        assert_eq!(r.mcu.rate_mhz(1), 10_000);
        r.events.clear();
        r.mcu.publish_volts(7.0);
        r.run_ms(20);
        assert_eq!(r.samples().0.len(), 1, "sequence numbers started over");
    }
}

#[test]
fn linux_service_restart_is_handled() {
    let mut r = Rig::new();
    r.run_ms(20);
    r.link = McuLink::new();
    r.events.clear();
    r.run_ms(4000);
    assert!(r.link.is_up());
    assert_eq!(r.sensors(), [1, 2]);
}

#[test]
fn silence_is_a_lost_link_on_both_sides() {
    let mut r = Rig::new();
    r.run_ms(20);
    r.lose = |_| true;
    let t = r.now();
    assert!(r.link.poll(t + 2_900_000_000).is_empty());
    assert_eq!(r.link.poll(t + 3_100_000_000), [McuEvent::Down]);
    r.link.take_output();
    (0..40).for_each(|_| r.mcu.advance(100_000));
    assert!(!r.mcu.linked());
    r.lose = |_| false;
    r.run_ms(600);
    assert!(r.link.is_up() && r.mcu.linked());
}

#[test]
fn faults_and_rejections_are_reported() {
    let mut r = Rig::new();
    r.run_ms(20);
    r.mcu.fault(1, 3);
    r.mcu.fail(true, false);
    r.link.configure(1, Some(5.0), r.now());
    r.step(1000);
    assert!(r.events.contains(&McuEvent::Fault { sensor: 1, fault: Fault::Hardware }));
    assert!(r.events.contains(&McuEvent::ConfigFailed { sensor: 1, fault: Some(Fault::Hardware) }));
    r.events.clear();
    r.mcu.publish_volts(0.0);
    r.run_ms(20);
    r.mcu.fail(false, true); // router refuses frames: MCU counts the samples
    for _ in 0..50 {
        r.mcu.publish_volts(0.0);
        r.step(1000);
    }
    r.mcu.fail(false, false);
    r.mcu.publish_volts(0.0);
    r.run_ms(1100);
    let (got, lost) = r.samples();
    assert_eq!((got.len() as u32 + lost, lost > 0), (52, true));
    let health = r.events.iter().rev().find_map(|e| if let McuEvent::Health(h) = e { Some(*h) } else { None }).unwrap();
    assert_eq!(health.samples_dropped, lost);
}

#[test]
fn every_corrupted_character_is_detected_by_both_sides() {
    let mut r = Rig::new();
    r.run_ms(20);
    let good = Frame::encode(Type::Config, 1, 1, &[1, 0x10, 0x27, 0, 0]);
    for i in 0..good.len() {
        let mut b = good.clone().into_bytes();
        b[i] = if b[i] == b'A' { b'B' } else { b'A' };
        let bad = String::from_utf8(b).unwrap();
        assert!(Frame::decode(&bad).is_err(), "position {i}");
        r.mcu.receive(&bad);
        assert_eq!(r.mcu.rate_mhz(1), 0, "position {i}");
    }
    r.mcu.receive(&good);
    assert_eq!(r.mcu.rate_mhz(1), 10_000);
}

proptest! {
    #[test]
    fn crc_implementations_agree(d in proptest::collection::vec(any::<u8>(), 0..300)) {
        prop_assert_eq!(firmware_crc32(&d), crc32fast::hash(&d));
    }
    #[test]
    fn garbage_never_breaks_either_side(texts in proptest::collection::vec("[A-Za-z0-9+/=]{0,240}", 1..20), payload in proptest::collection::vec(any::<u8>(), 0..150), kind in 0usize..11) {
        use Type::*;
        let mut r = Rig::new();
        r.run_ms(10);
        for t in &texts {
            let _ = r.link.on_text(t, 1);
            r.mcu.receive(t);
        }
        // Valid framing around hostile payloads.
        let t = [Hello, SensorInfo, Samples, Health, Fault, TimeResponse, Welcome, Config, TimeRequest, Ack, Nack][kind];
        let f = Frame::encode(t, 0, 0, &payload);
        let _ = r.link.on_text(&f, 1);
        r.mcu.receive(&f);
        r.mcu.advance(1000);
    }
}
