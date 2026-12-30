//! Host integration tests: real nodes over loopback sockets with SIMULATED
//! data. They say nothing about physical radios, sensors or ARM hardware.

mod util;
use sb_core::*;
use sb_protocol::*;
use sb_recorder::{export_wav, verify_session, Manifest, Mode, RecorderState, Selection};
use sb_transport::{connect_tcp, Link, LinkProvider};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use util::*;

const WAIT: Duration = Duration::from_secs(15);

fn pair() -> (Rig, Rig) {
    let (phone, pi) = (rig(DeviceKind::Android), rig(DeviceKind::RaspberryPi));
    phone.pair_with(&pi);
    (phone, pi)
}

#[test]
fn pairing_is_one_time_and_wrong_codes_are_limited() {
    let (phone, pi) = (rig(DeviceKind::Android), rig(DeviceKind::RaspberryPi));
    let link = || connect_tcp(pi.addr, WAIT).unwrap();
    assert!(phone.node.pair(link(), PairingCode::generate().unwrap()).is_err(), "pairing closed");
    let good = pi.node.open_pairing(Duration::from_secs(60)).unwrap();
    for _ in 0..5 {
        let e = phone.node.pair(link(), PairingCode::generate().unwrap()).unwrap_err();
        assert!(matches!(e, CoreError::Refused), "{e}");
    }
    wait("lockout", || pi.saw(|e| *e == Event::PairingFailed { attempts_left: 0 }));
    assert!(phone.node.pair(link(), good).is_err(), "even the right code is dead after five failures");
    assert!(phone.node.trusted().is_empty() && pi.node.trusted().is_empty());
    phone.pair_with(&pi);
    let again = pi.node.open_pairing(Duration::ZERO).unwrap();
    assert!(phone.node.pair(link(), again).is_err(), "expired");
}

/// An attacker answering in place of the Pi does not know the code. The phone
/// must not store the attacker's key even though the handshake messages parse.
#[test]
fn phone_does_not_trust_an_impostor_during_pairing() {
    let (phone, mallory) = (rig(DeviceKind::Android), rig(DeviceKind::RaspberryPi));
    let _open = mallory.node.open_pairing(Duration::from_secs(60)).unwrap();
    let code_shown_by_real_pi = PairingCode::generate().unwrap();
    assert!(phone.node.pair(connect_tcp(mallory.addr, WAIT).unwrap(), code_shown_by_real_pi).is_err());
    assert!(phone.node.trusted().is_empty());
}

#[test]
fn unpaired_and_unpaired_again_devices_cannot_connect() {
    let (phone, pi) = pair();
    phone.connect(&pi);
    pi.node.unpair(phone.id()).unwrap();
    wait("drop", || !phone.connected(&pi));
    std::thread::sleep(Duration::from_millis(400));
    assert!(!phone.connected(&pi));
    let other = rig(DeviceKind::Android);
    assert!(matches!(other.node.connect(pi.id(), vec![]), Err(CoreError::NotPaired(_))));
}

#[test]
fn sensors_flow_both_ways_at_the_same_time() {
    let (phone, pi) = pair();
    phone.add_sensor(1);
    pi.add_sensor(2);
    phone.connect(&pi);
    phone.subscribe(&pi, 2);
    phone.node.push_stream(pi.id(), StreamId(1), Some(100.0), true).unwrap();
    wait("open", || pi.saw(|e| matches!(e, Event::StreamOpened { stream: StreamId(1), .. })));
    assert_eq!(pi.log.demand.lock().unwrap()[&SensorId(2)], Some(100.0));
    let (p2, i2) = (phone.node.clone(), pi.node.clone());
    let up = std::thread::spawn(move || (0..2000u64).for_each(|n| p2.publish(SensorId(1), n, 3, SampleValues::F32(vec![n as f32])).unwrap()));
    let down = std::thread::spawn(move || (0..2000u64).for_each(|n| i2.publish(SensorId(2), n, 3, SampleValues::F32(vec![n as f32])).unwrap()));
    up.join().unwrap();
    down.join().unwrap();
    wait("uplink", || pi.count(&phone, 1) == 2000);
    wait("downlink", || phone.count(&pi, 2) == 2000);
    for (i, s) in phone.got(&pi, 2).iter().enumerate() {
        assert_eq!((s.sequence, s.timestamp_ns, &s.values), (i as u64, i as u64, &SampleValues::F32(vec![i as f32])));
    }
    let p = phone.peer(&pi);
    assert_eq!(p.incoming.iter().map(|s| s.missing + s.duplicates).sum::<u64>(), 0);
    wait("clock", || phone.peer(&pi).clock.is_some_and(|c| c.samples >= 4));
    let c = phone.peer(&pi).clock.unwrap();
    // Same host clock: the true offset is zero, so the bound must cover it.
    assert!(c.offset_ns.unsigned_abs() <= c.uncertainty_ns, "{c:?}");
}

#[test]
fn several_devices_are_independent() {
    let (phone, pi) = pair();
    let uno = rig(DeviceKind::ArduinoUnoQ);
    phone.pair_with(&uno);
    for d in [&pi, &uno] {
        d.add_sensor(1);
        phone.connect(d);
        phone.subscribe(d, 1);
    }
    phone.add_sensor(9);
    phone.node.push_stream(uno.id(), StreamId(9), None, true).unwrap();
    (0..50).for_each(|n| {
        pi.publish(1, n);
        uno.publish(1, n);
        phone.publish(9, n);
    });
    wait("both", || phone.count(&pi, 1) == 50 && phone.count(&uno, 1) == 50 && uno.count(&phone, 9) == 50);
    assert_eq!(pi.count(&phone, 9), 0, "not subscribed, not sent");
    phone.node.disconnect(pi.id());
    wait("pi gone", || !phone.connected(&pi));
    (50..60).for_each(|n| uno.publish(1, n));
    wait("uno continues", || phone.count(&uno, 1) == 60);
    assert!(phone.connected(&uno));
}

#[test]
fn capabilities_and_faults_propagate() {
    let (phone, pi) = pair();
    phone.connect(&pi);
    pi.add_sensor(1);
    let status = || phone.node.remote_device(pi.id()).unwrap().info.sensors.first().map(|s| (s.availability, s.error.clone()));
    wait("sensor", || status().is_some());
    pi.node.set_sensor_status(SensorId(1), Availability::Faulted, Some("i2c nack".into())).unwrap();
    wait("fault", || status() == Some((Availability::Faulted, Some("i2c nack".into()))));
    pi.log.refuse_demand.store(true, std::sync::atomic::Ordering::Relaxed);
    let spec = |id| StreamSpec::Sensor { sensor_id: SensorId(id), rate_hz: 1.0 };
    let r1 = phone.node.subscribe(pi.id(), spec(1)).unwrap();
    let r2 = phone.node.subscribe(pi.id(), spec(77)).unwrap();
    let failed = |id, c| phone.saw(|e| matches!(e, Event::RequestFailed { request_id, code, .. } if *request_id == id && *code == c));
    wait("controller error", || failed(r1, ErrorCode::Unavailable));
    wait("unknown sensor", || failed(r2, ErrorCode::UnknownSensor));
    pi.node.remove_sensor(SensorId(1)).unwrap();
    wait("removed", || status().is_none());
}

#[test]
fn the_phone_does_not_let_peers_activate_its_sensors() {
    let (phone, pi) = pair();
    phone.add_sensor(1);
    phone.connect(&pi);
    let id = pi.node.subscribe(phone.id(), StreamSpec::Sensor { sensor_id: SensorId(1), rate_hz: 1.0 }).unwrap();
    wait("refusal", || pi.saw(|e| matches!(e, Event::RequestFailed { request_id, .. } if *request_id == id)));
    let id = pi.node.control_remote_recording(phone.id(), RecordingCommand::Start { streams: vec![] }).unwrap();
    wait("refusal", || pi.saw(|e| matches!(e, Event::RequestFailed { request_id, .. } if *request_id == id)));
    assert!(phone.log.demand_changes.lock().unwrap().is_empty());
    assert_eq!(phone.node.recorder().status().state, RecorderState::Off);
}

#[test]
fn a_shared_sensor_runs_at_the_highest_demanded_rate() {
    let (phone, pi) = pair();
    pi.add_sensor(1);
    phone.connect(&pi);
    pi.node.enable_sensor(SensorId(1), Some(10.0)).unwrap();
    phone.subscribe(&pi, 1); // 100 Hz
    let rate = || pi.log.demand.lock().unwrap()[&SensorId(1)];
    wait("raised", || rate() == Some(100.0));
    phone.node.unsubscribe(pi.id(), StreamId(1)).unwrap();
    wait("lowered", || rate() == Some(10.0));
    pi.node.enable_sensor(SensorId(1), None).unwrap();
    assert_eq!(rate(), None);
}

/// Section 10.3, cases 1-4: switching recording must not touch streaming.
#[test]
fn recording_toggles_do_not_disturb_streams_or_links() {
    let (phone, pi) = pair();
    phone.add_sensor(1);
    pi.add_sensor(2);
    phone.connect(&pi);
    phone.subscribe(&pi, 2);
    phone.node.push_stream(pi.id(), StreamId(1), Some(100.0), true).unwrap();
    let started = phone.peer(&pi).connected_for.unwrap();
    let demand_before = pi.log.demand_changes.lock().unwrap().len();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let feeders: Vec<_> = [(phone.node.clone(), 1), (pi.node.clone(), 2)]
        .into_iter()
        .map(|(n, id)| {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut i = 0u64;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    n.publish(SensorId(id), i, 3, SampleValues::F32(vec![i as f32])).unwrap();
                    i += 1;
                    std::thread::sleep(Duration::from_micros(500));
                }
                i
            })
        })
        .collect();
    let recordings = phone.dir.path().join("recordings");
    std::thread::sleep(Duration::from_millis(200));
    assert!(!recordings.exists(), "recording OFF persists nothing");
    let mut names = vec![phone.node.start_recording(Selection::mode(Mode::Bidirectional)).unwrap()];
    std::thread::sleep(Duration::from_millis(300));
    names.push(phone.node.restart_recording().unwrap());
    std::thread::sleep(Duration::from_millis(300));
    phone.node.stop_recording().unwrap();
    assert!(phone.node.recorder().wait_finalized(WAIT));
    names.push(phone.node.start_recording(Selection::mode(Mode::Downlink)).unwrap());
    std::thread::sleep(Duration::from_millis(200));
    phone.node.stop_recording().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let sent: Vec<u64> = feeders.into_iter().map(|f| f.join().unwrap()).collect();
    wait("everything delivered", || pi.count(&phone, 1) as u64 == sent[0] && phone.count(&pi, 2) as u64 == sent[1]);
    assert!(phone.peer(&pi).connected_for.unwrap() > started, "same session throughout");
    assert_eq!(phone.log.events.lock().unwrap().iter().filter(|e| matches!(e, Event::Connection { state: ConnectionState::Connected, .. })).count(), 1);
    assert_eq!(pi.log.demand_changes.lock().unwrap().len(), demand_before);
    assert!(phone.node.recorder().wait_finalized(WAIT));
    for (i, n) in names.iter().enumerate() {
        assert!(verify_session(&recordings, n).unwrap().is_intact());
        let m = Manifest::load(&recordings.join(n)).unwrap();
        assert_eq!(m.streams.len(), if i == 2 { 1 } else { 2 });
        for s in &m.streams {
            assert!(s.records > 50, "{}", s.records);
            assert_eq!((s.missing, s.dropped), (0, 0));
            assert_eq!(s.records, s.last_sequence.unwrap() - s.first_sequence.unwrap() + 1);
        }
    }
}

#[test]
fn embedded_node_records_locally_on_request_and_through_an_outage() {
    let (phone, pi) = pair();
    pi.add_sensor(1);
    let relay = Relay::new(pi.addr, TransportKind::Wifi);
    phone.connect_via(&pi, vec![relay.clone()]);
    phone.node.configure_remote_sensor(pi.id(), SensorId(1), Some(100.0)).unwrap();
    phone.subscribe(&pi, 1);
    phone.node.control_remote_recording(pi.id(), RecordingCommand::Start { streams: vec![] }).unwrap();
    wait("remote recording", || phone.peer(&pi).recording.is_some_and(|r| r.state == RecordingState::Recording));
    (0..100).for_each(|n| pi.publish(1, n));
    wait("first part", || phone.count(&pi, 1) == 100);
    relay.cut();
    wait("cut", || !pi.connected(&phone));
    (100..200).for_each(|n| pi.publish(1, n));
    assert_eq!(pi.log.demand.lock().unwrap()[&SensorId(1)], Some(100.0), "acquisition continues offline");
    relay.restore();
    wait("back", || phone.connected(&pi) && pi.peer(&phone).outgoing.contains(&StreamId(1)));
    (200..300).for_each(|n| pi.publish(1, n));
    wait("last part", || phone.got(&pi, 1).last().is_some_and(|s| s.sequence == 299));
    phone.node.control_remote_recording(pi.id(), RecordingCommand::Stop).unwrap();
    wait("stopped", || pi.node.recorder().status().state == RecorderState::Off && pi.node.recorder().status().session.is_some());
    let name = pi.node.recorder().status().session.unwrap();
    let m = Manifest::load(&pi.dir.path().join("recordings").join(name)).unwrap();
    assert_eq!((m.streams[0].records, m.streams[0].missing), (300, 0), "the local copy has no hole");
    // The phone's copy does, and says so.
    let s = &phone.peer(&pi).incoming[0];
    assert_eq!((s.received, s.missing, s.duplicates), (200, 100, 0));
}

#[test]
fn choosing_another_way_to_connect_is_not_a_disconnection() {
    struct Slow;
    impl LinkProvider for Slow {
        fn kind(&self) -> TransportKind {
            TransportKind::BluetoothClassic
        }
        fn connect(&self) -> std::io::Result<Link> {
            std::thread::sleep(Duration::from_millis(400));
            Err(std::io::ErrorKind::TimedOut.into())
        }
    }
    let (phone, pi) = pair();
    let relay = Relay::new(pi.addr, TransportKind::Wifi);
    relay.cut();
    phone.node.connect(pi.id(), vec![relay]).unwrap();
    wait("first way fails", || phone.peer(&pi).state == ConnectionState::Reconnecting);
    phone.node.connect(pi.id(), vec![Arc::new(Slow)]).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(phone.peer(&pi).state, ConnectionState::Connecting);
    assert!(!phone.saw(|e| matches!(e, Event::Connection { state: ConnectionState::Disconnected, .. })));
}

#[test]
fn link_loss_reconnects_and_restores_every_stream() {
    let (phone, pi) = pair();
    phone.add_sensor(1);
    pi.add_sensor(2);
    let relay = Relay::new(pi.addr, TransportKind::Wifi);
    phone.connect_via(&pi, vec![relay.clone()]);
    phone.subscribe(&pi, 2);
    phone.node.push_stream(pi.id(), StreamId(1), Some(10.0), true).unwrap();
    for round in 0..3u64 {
        relay.cut();
        wait("loss noticed", || !phone.connected(&pi) && !pi.connected(&phone));
        relay.restore();
        wait("reconnected", || phone.connected(&pi) && pi.connected(&phone));
        wait("streams", || phone.peer(&pi).outgoing == [StreamId(1)] && pi.peer(&phone).outgoing == [StreamId(2)]);
        phone.publish(1, round);
        pi.publish(2, round);
        wait("data", || pi.count(&phone, 1) as u64 == round + 1 && phone.count(&pi, 2) as u64 == round + 1);
    }
    assert_eq!(phone.log.demand_changes.lock().unwrap().len(), 1, "sensors were not restarted");
}

#[test]
fn corrupted_records_end_the_session_and_never_surface() {
    let (phone, pi) = pair();
    pi.add_sensor(1);
    let relay = Relay::new(pi.addr, TransportKind::Wifi);
    phone.connect_via(&pi, vec![relay.clone()]);
    phone.subscribe(&pi, 1);
    let auth_failure = |r: &Rig| r.saw(|e| matches!(e, Event::Connection { detail: Some(d), .. } if d.contains("authentication")));
    relay.flip_byte.store(true, std::sync::atomic::Ordering::Relaxed);
    (0..20).for_each(|n| pi.publish(1, n));
    wait("detected", || auth_failure(&phone) || auth_failure(&pi));
    wait("recovered", || phone.connected(&pi) && pi.peer(&phone).outgoing.contains(&StreamId(1)));
    for s in phone.got(&pi, 1) {
        assert_eq!(s.values, SampleValues::F32(vec![s.sequence as f32]));
    }
}

/// Failover to a second transport and back, with a recording running. The
/// "Bluetooth" link is a TCP relay labelled as such: this checks the switching
/// logic, not a radio.
#[test]
fn failover_and_return_keep_the_recording_consistent() {
    let (phone, pi) = pair();
    pi.add_sensor(1);
    let wifi = Relay::new(pi.addr, TransportKind::Wifi);
    let bt = Relay::new(pi.addr, TransportKind::BluetoothClassic);
    phone.connect_via(&pi, vec![wifi.clone(), bt]);
    phone.subscribe(&pi, 1);
    phone.node.start_recording(Selection::mode(Mode::Downlink)).unwrap();
    let mut n = 0;
    let mut feed = |count| {
        (0..count).for_each(|_| {
            pi.publish(1, n);
            n += 1;
        })
    };
    feed(50);
    wait("wifi data", || phone.count(&pi, 1) == 50);
    wifi.cut();
    wait("bluetooth", || phone.peer(&pi).transport == Some(TransportKind::BluetoothClassic) && pi.peer(&phone).outgoing.contains(&StreamId(1)));
    feed(50);
    wait("bluetooth data", || phone.count(&pi, 1) == 100);
    wifi.restore();
    wait("back on wifi", || phone.peer(&pi).transport == Some(TransportKind::Wifi) && pi.peer(&phone).outgoing.contains(&StreamId(1)));
    feed(50);
    wait("wifi data again", || phone.count(&pi, 1) == 150);
    let name = phone.node.stop_recording().unwrap();
    assert!(phone.node.recorder().wait_finalized(WAIT));
    let m = Manifest::load(&phone.dir.path().join("recordings").join(&name)).unwrap();
    assert_eq!((m.streams[0].records, m.streams[0].missing, m.streams.len()), (150, 0, 1));
    assert_eq!(m.clocks.len(), 2);
}

fn fake_frame(n: usize, key: bool) -> Vec<u8> {
    let mut f = vec![0, 0, 0, 1, if key { 0x65 } else { 0x41 }];
    f.extend((0..if key { 60_000 } else { 9_000 }).map(|i| ((i * 7 + n) % 255) as u8 | 1));
    f
}
const SPS_PPS: &[u8] = &[0, 0, 0, 1, 0x67, 0x42, 0, 0x1f, 0xaa, 0, 0, 0, 1, 0x68, 0xce, 1];

#[test]
fn video_uses_udp_and_arrives_complete() {
    let (phone, pi) = pair();
    phone.node.upsert_camera(camera()).unwrap();
    phone.node.publish_codec_config(0, 90, SPS_PPS).unwrap();
    phone.connect(&pi);
    wait("udp path", || phone.peer(&pi).datagram_path && pi.peer(&phone).datagram_path);
    phone.node.push_stream(pi.id(), StreamId::for_camera(0), None, true).unwrap();
    assert!(phone.saw(|e| matches!(e, Event::KeyframeNeeded { camera_id: 0 })));
    wait("open", || pi.saw(|e| matches!(e, Event::StreamOpened { .. })));
    for n in 0..60 {
        phone.node.publish_frame(0, n as u64 * 33_000_000, n % 30 == 0, 90, &fake_frame(n, n % 30 == 0)).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    wait("frames", || pi.log.frames.lock().unwrap().len() >= 55);
    let f = pi.log.frames.lock().unwrap();
    for (seq, ts, key, _, data) in f.iter() {
        let n = *seq as usize;
        let want = if *key { [SPS_PPS, &fake_frame(n, true)].concat() } else { fake_frame(n, false) };
        assert_eq!((ts, data == &want), (&(n as u64 * 33_000_000), true));
    }
    assert!(phone.peer(&pi).tx_datagrams > 500);
}

#[test]
fn video_is_refused_on_bluetooth_and_sensors_still_work() {
    let (phone, pi) = pair();
    phone.node.upsert_camera(camera()).unwrap();
    phone.add_sensor(1);
    phone.connect_via(&pi, vec![Relay::new(pi.addr, TransportKind::BluetoothLe)]);
    assert!(phone.node.push_stream(pi.id(), StreamId::for_camera(0), None, true).is_err());
    phone.node.push_stream(pi.id(), StreamId(1), None, true).unwrap();
    phone.publish(1, 0);
    wait("sensor", || pi.count(&phone, 1) == 1);
}

/// 20 ms of stereo sound; every value depends on its position.
fn speak(r: &Rig, id: u32, n: u64) -> Vec<i16> {
    let pcm: Vec<i16> = (n * 960..(n + 1) * 960).flat_map(|f| [(f * 7 % 30_011) as i16, (f * 3 % 29_989) as i16]).collect();
    r.node.publish_sound(SensorId(id), n * 20_000_000, n * 960, 48_000, 2, pcm.clone()).unwrap();
    pcm
}

/// A microphone is demanded like a sensor. Its sound arrives unchanged on both
/// paths, and both sides can record it.
#[test]
fn sound_arrives_and_is_recorded_bit_by_bit() {
    for qos in [TelemetryQos::Reliable, TelemetryQos::LowLatency] {
        let (phone, pi) = pair();
        phone.node.set_telemetry_qos(qos);
        phone.node.upsert_sensor(microphone(9)).unwrap();
        phone.connect(&pi);
        wait("udp", || phone.peer(&pi).datagram_path);
        assert_eq!(pi.node.remote_device(phone.id()).unwrap().info.sensors, [microphone(9)]);
        phone.node.push_stream(pi.id(), StreamId(9), Some(47_000.0), true).unwrap();
        assert_eq!(phone.log.demand.lock().unwrap()[&SensorId(9)], Some(48_000.0), "nearest possible rate");
        wait("stream", || pi.saw(|e| matches!(e, Event::StreamOpened { .. })));
        let names: Vec<_> = [&phone, &pi].iter().map(|r| r.node.start_recording(Selection::mode(Mode::Full)).unwrap()).collect();
        let udp_before = phone.peer(&pi).tx_datagrams;
        let mut sent = Vec::new();
        for n in 0..100 {
            sent.extend(speak(&phone, 9, n));
            std::thread::sleep(Duration::from_millis(2));
        }
        wait("sound", || pi.log.sound.lock().unwrap().len() == 100);
        let by_udp = phone.peer(&pi).tx_datagrams - udp_before;
        assert_eq!(by_udp > 100, qos == TelemetryQos::LowLatency, "{by_udp}");
        let mut got = pi.log.sound.lock().unwrap().clone();
        got.sort_by_key(|s| s.0);
        assert!(got.iter().enumerate().all(|(i, s)| (s.0, s.1, s.3.first_frame, s.3.take) == (i as u64, i as u64 * 20_000_000, i as u64 * 960, 1)));
        assert!(got.iter().flat_map(|s| &s.3.pcm).eq(&sent));
        assert_eq!(pi.peer(&phone).incoming[0].missing, 0);
        for (r, n) in [&phone, &pi].iter().zip(&names) {
            r.node.stop_recording().unwrap();
            assert!(r.node.recorder().wait_finalized(WAIT));
            let root = r.node.recorder().root();
            assert!(verify_session(root, n).unwrap().is_intact());
            let v = export_wav(root, n, None, &r.dir.path().join("wav")).unwrap();
            assert_eq!((v.len(), v[0].frames, v[0].filled_frames), (1, 96_000, 0));
            let file = std::fs::read(&v[0].path).unwrap();
            assert!(file[44..].iter().copied().eq(sent.iter().flat_map(|v| v.to_le_bytes())));
        }
    }
}

#[test]
fn sound_must_continue_its_take() {
    let phone = rig(DeviceKind::Android);
    phone.node.upsert_sensor(microphone(9)).unwrap();
    phone.add_sensor(1);
    let put = |id, first, rate, n| phone.node.publish_sound(SensorId(id), 0, first, rate, 2, vec![0; n]);
    put(9, 0, 48_000, 960).unwrap();
    put(9, 480, 48_000, 960).unwrap();
    put(9, 5000, 48_000, 960).unwrap(); // some was lost
    assert!(put(9, 480, 48_000, 960).is_err(), "backwards");
    assert!(put(9, 9000, 16_000, 960).is_err(), "another rate without a new take");
    put(9, 0, 16_000, 960).unwrap();
    assert!(put(9, 480, 16_000, 961).is_err(), "half a frame");
    assert!(put(1, 0, 16_000, 960).is_err(), "not a microphone");
    assert!(phone.node.publish_sound(SensorId(9), 0, 0, 16_000, 1, vec![0; 960]).is_err(), "mono from a stereo microphone");
    assert!(phone.node.publish(SensorId(9), 0, 0, SampleValues::I32(vec![1, 2])).is_err(), "not a sample");
}

#[test]
fn sound_is_refused_on_bluetooth_le_and_by_the_phone() {
    let (phone, pi) = pair();
    phone.node.upsert_sensor(microphone(9)).unwrap();
    phone.connect_via(&pi, vec![Relay::new(pi.addr, TransportKind::BluetoothLe)]);
    let e = phone.node.push_stream(pi.id(), StreamId(9), None, true).unwrap_err();
    assert!(e.to_string().contains("too slow"), "{e}");
    assert_eq!(phone.log.demand.lock().unwrap()[&SensorId(9)], None, "a refused stream must not leave the microphone on");
    let id = pi.node.subscribe(phone.id(), StreamSpec::Sensor { sensor_id: SensorId(9), rate_hz: 48_000.0 }).unwrap();
    wait("refusal", || pi.saw(|e| matches!(e, Event::RequestFailed { request_id, .. } if *request_id == id)));
    assert_eq!(phone.log.demand.lock().unwrap()[&SensorId(9)], None, "a board cannot switch on the microphone");
}

#[test]
fn a_microphone_stops_when_the_user_disconnects() {
    let (phone, pi) = pair();
    phone.node.upsert_sensor(microphone(9)).unwrap();
    phone.connect(&pi);
    phone.node.push_stream(pi.id(), StreamId(9), Some(48_000.0), true).unwrap();
    let demand = || phone.log.demand.lock().unwrap()[&SensorId(9)];
    assert_eq!(demand(), Some(48_000.0));
    phone.node.disconnect(pi.id());
    assert_eq!(demand(), None);
    wait("gone", || !pi.node.peers().iter().any(|p| p.state == ConnectionState::Connected));
    phone.connect(&pi);
    assert_eq!((demand(), phone.peer(&pi).outgoing.len()), (None, 0), "connecting again must not switch it on");
}

/// Software from before sound existed could not even read the description.
#[test]
fn an_older_device_is_not_told_about_microphones() {
    let old = rig_with(DeviceKind::Android, Tuning { max_protocol: 1, ..tuning() }, Identity::generate().unwrap(), TrustStore::in_memory());
    let pi = rig(DeviceKind::RaspberryPi);
    old.pair_with(&pi);
    pi.node.upsert_sensor(microphone(9)).unwrap();
    pi.add_sensor(1);
    old.connect(&pi);
    let seen = || old.node.remote_device(pi.id()).unwrap().info.sensors.iter().map(|s| s.sensor_id.0).collect::<Vec<_>>();
    assert_eq!(seen(), [1]);
    pi.node.upsert_sensor(microphone(10)).unwrap();
    pi.add_sensor(2);
    wait("news", || seen() == [1, 2]);
    let e = pi.node.push_stream(old.id(), StreamId(9), None, true).unwrap_err();
    assert!(e.to_string().contains("too old"), "{e}");
    old.subscribe(&pi, 1);
    pi.publish(1, 0);
    wait("sensor", || old.count(&pi, 1) == 1);
}

/// Low-latency mode sends telemetry by UDP; injected junk and replays of real
/// datagrams must be rejected without disturbing the session.
#[test]
fn hostile_datagrams_are_ignored() {
    let (phone, pi) = pair();
    pi.add_sensor(1);
    phone.connect(&pi);
    pi.node.set_telemetry_qos(TelemetryQos::LowLatency);
    wait("udp", || pi.peer(&phone).datagram_path);
    phone.subscribe(&pi, 1);
    let attacker = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    for len in [0, 1, 16, 32, 200, 1500] {
        attacker.send_to(&vec![1u8; len], pi.addr).unwrap();
    }
    (0..100).for_each(|n| pi.publish(1, n));
    wait("data", || phone.count(&pi, 1) == 100);
    assert!(phone.connected(&pi));
}

#[test]
fn malformed_tcp_clients_are_dropped() {
    use std::io::{Read, Write};
    let (phone, pi) = pair();
    for junk in [&b"GET / HTTP/1.1\r\n\r\n"[..], &[0xff; 64], &[8, 0, 0, 0, b'S', b'B', b'R', b'G', b'C', 1, 1, 9], &[0, 0, 0, 0]] {
        let mut s = std::net::TcpStream::connect(pi.addr).unwrap();
        s.set_read_timeout(Some(WAIT)).unwrap();
        s.write_all(junk).unwrap();
        let mut b = [0u8; 16];
        assert!(!matches!(s.read(&mut b), Ok(1..)), "no answer to junk");
    }
    phone.connect(&pi);
}

#[test]
fn discovery_reports_pairing_state() {
    let pi = rig(DeviceKind::RaspberryPi);
    let at = pi.node.serve_discovery(SocketAddr::from(LOOPBACK)).unwrap();
    let find = || sb_transport::discovery::discover(&[at], Duration::from_millis(200)).unwrap().remove(0);
    let d = find();
    assert_eq!((d.addr, d.announcement.device_id, d.announcement.pairing_open), (pi.addr, pi.id(), false));
    let _code = pi.node.open_pairing(Duration::from_secs(60)).unwrap();
    assert!(find().announcement.pairing_open);
}

#[test]
fn sessions_are_rekeyed_by_a_fresh_handshake_when_they_expire() {
    let t = Tuning { session_lifetime: Duration::from_millis(1500), ..tuning() };
    let phone = rig_with(DeviceKind::Android, t, Identity::generate().unwrap(), TrustStore::in_memory());
    let pi = rig(DeviceKind::RaspberryPi);
    phone.pair_with(&pi);
    phone.connect(&pi);
    let connects = || phone.log.events.lock().unwrap().iter().filter(|e| matches!(e, Event::Connection { state: ConnectionState::Connected, .. })).count();
    wait("second session", || connects() >= 2);
}

/// A restarted device starts its sequence numbers again at zero.
#[test]
fn data_from_a_restarted_device_is_not_discarded() {
    let phone = rig(DeviceKind::Android);
    let secret = Identity::generate().unwrap().export_secret();
    let id = || Identity::import_secret(secret.as_slice()).unwrap();
    let pi = rig_with(DeviceKind::RaspberryPi, tuning(), id(), TrustStore::in_memory());
    phone.pair_with(&pi);
    let phone_key = pi.node.trusted()[0].public_key;
    pi.add_sensor(1);
    phone.connect(&pi);
    phone.subscribe(&pi, 1);
    (0..500).for_each(|n| pi.publish(1, n));
    wait("before", || phone.count(&pi, 1) == 500);
    drop(pi);
    let mut trust = TrustStore::in_memory();
    trust.add(phone_key, "phone", 0).unwrap();
    let pi = rig_with(DeviceKind::RaspberryPi, tuning(), id(), trust);
    pi.add_sensor(1);
    phone.connect(&pi);
    wait("resubscribed", || pi.peer(&phone).outgoing.contains(&StreamId(1)));
    (0..20).for_each(|n| pi.publish(1, n));
    wait("after", || phone.count(&pi, 1) == 520);
}

#[test]
fn unreachable_provider_reports_and_keeps_trying() {
    let (phone, pi) = pair();
    let relay = Relay::new(pi.addr, TransportKind::Wifi);
    relay.cut();
    phone.node.connect(pi.id(), vec![relay.clone() as Arc<dyn LinkProvider>]).unwrap();
    wait("error shown", || phone.peer(&pi).detail.is_some());
    relay.restore();
    wait("connected", || phone.connected(&pi));
}

#[test]
fn microcontroller_clocks_can_be_aligned_from_a_recording() {
    let (phone, uno) = pair();
    phone.connect(&uno);
    wait("clock", || phone.peer(&uno).clock.is_some());
    // MCU time + 5 s = Linux time.
    uno.node.publish_clock_relation(ClockDomain::McuUptime, 5_000_000_000, 700);
    std::thread::sleep(Duration::from_millis(200));
    for r in [&phone, &uno] {
        let name = r.node.start_recording(Selection::mode(Mode::Full)).unwrap();
        r.node.stop_recording().unwrap();
        assert!(r.node.recorder().wait_finalized(WAIT));
        let m = Manifest::load(&r.node.recorder().root().join(name)).unwrap();
        let c = |d| m.clocks.iter().find(|c| c.device_id == uno.id() && c.domain == d).unwrap();
        let (linux, mcu) = (c(ClockDomain::LinuxBoottime), c(ClockDomain::McuUptime));
        assert_eq!(mcu.offset_ns, linux.offset_ns - 5_000_000_000);
        assert_eq!(mcu.uncertainty_ns, linux.uncertainty_ns + 700);
    }
}
