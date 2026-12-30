//! Exercises the exported API from Rust. The Kotlin side is tested separately.
use sensbridge::*;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct App {
    demand: Mutex<Vec<(u32, Option<f64>)>>,
    samples: Mutex<Vec<SampleBlock>>,
    slow: std::sync::atomic::AtomicBool,
}
impl AppCallbacks for App {
    fn on_event(&self, _: AppEvent) {}
    fn on_samples(&self, _: String, _: u32, b: SampleBlock) {
        self.samples.lock().unwrap().push(b);
        if self.slow.load(std::sync::atomic::Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    fn on_video(&self, _: VideoPacket) {}
    fn set_sensor_demand(&self, s: u32, r: Option<f64>) -> Result<f64, SensorControlError> {
        self.demand.lock().unwrap().push((s, r));
        Ok(r.unwrap_or(0.0))
    }
}

fn sensor() -> SensorInfo {
    SensorInfo {
        id: 1,
        kind: SensorType::Accelerometer,
        name: "test".into(),
        vendor: None,
        version: None,
        unit: "m/s^2".into(),
        value_type: ValueType::F32,
        channels: vec!["x".into(), "y".into(), "z".into()],
        range_min: None,
        range_max: None,
        resolution: None,
        power_ma: None,
        min_rate_hz: Some(1.0),
        max_rate_hz: Some(200.0),
        discrete_rates_hz: vec![],
        current_rate_hz: None,
        method: Acquisition::Simulated,
        clock: ClockSource::AndroidElapsedRealtime,
        state: SensorState::Available,
        error: None,
        simulated: true,
    }
}

fn app(dir: &std::path::Path) -> (Arc<App>, Arc<SensBridge>) {
    let cb = Arc::new(App::default());
    let settings = Settings {
        device_name: "Phone".into(),
        app_version: "test".into(),
        state_dir: dir.join("state").to_string_lossy().into(),
        recordings_dir: dir.join("rec").to_string_lossy().into(),
        keep_free_bytes: 0,
        drop_video_first: false,
    };
    (cb.clone(), SensBridge::new(settings, generate_identity().unwrap(), cb).unwrap())
}

#[test]
fn records_locally_without_any_device_and_only_on_request() {
    let dir = tempfile::tempdir().unwrap();
    let (cb, b) = app(dir.path());
    b.put_sensor(sensor()).unwrap();
    assert_eq!(b.enable_sensor(1, Some(50.0)).unwrap(), Some(50.0));
    assert_eq!(cb.demand.lock().unwrap().last(), Some(&(1, Some(50.0))));
    let publish = |n: std::ops::Range<u64>| n.for_each(|i| b.publish_f32(1, 1000 + i, 3, vec![i as f32, 0.0, 9.8]).unwrap());
    publish(0..50);
    assert_eq!((b.recording_status().state, b.recordings().unwrap().len()), (RecordState::Off, 0));

    let name = b.start_recording(RecordMode::Uplink, vec![], vec![]).unwrap();
    publish(50..150);
    b.stop_recording().unwrap();
    assert!(b.wait_recording_finished(10_000));
    publish(150..200);

    let saved = b.recordings().unwrap();
    assert_eq!((saved.len(), saved[0].status.as_str(), saved[0].streams[0].records), (1, "complete", 100));
    assert!(saved[0].streams[0].simulated);
    assert!(b.verify_recording(name.clone()).unwrap().intact);
    let series = b.load_series(name.clone(), saved[0].streams[0].key.clone(), 1000).unwrap();
    assert_eq!((series.channels, series.timestamps_ns.len(), series.values[0]), (3, 100, 50.0));
    let csv = b.export_csv(name.clone(), dir.path().join("out").to_string_lossy().into()).unwrap();
    assert_eq!(std::fs::read_to_string(&csv[0]).unwrap().lines().count(), 101);
    b.delete_recording(name).unwrap();
    assert!(b.recordings().unwrap().is_empty());
    b.shutdown();
}

#[test]
fn records_sound_and_exports_it() {
    let dir = tempfile::tempdir().unwrap();
    let (cb, b) = app(dir.path());
    let mic = SensorInfo {
        id: 0x7e0f_0001,
        kind: SensorType::Microphone,
        unit: String::new(),
        value_type: ValueType::I16,
        channels: vec!["left".into(), "right".into()],
        min_rate_hz: Some(16_000.0),
        max_rate_hz: Some(48_000.0),
        discrete_rates_hz: vec![16_000.0, 48_000.0],
        ..sensor()
    };
    b.put_sensor(mic.clone()).unwrap();
    b.enable_sensor(mic.id, Some(16_000.0)).unwrap();
    let name = b.start_recording(RecordMode::Full, vec![], vec![]).unwrap();
    // Half of full scale on the left, silence on the right; block 5 is lost.
    let pcm: Vec<u8> = (0..320).flat_map(|_| [0, 0x40, 0, 0]).collect();
    for n in (0..10).filter(|n| *n != 5) {
        b.publish_sound(mic.id, n * 20_000_000, n * 320, 16_000, 2, pcm.clone()).unwrap();
    }
    assert!(b.publish_sound(mic.id, 0, 9999, 16_000, 2, vec![0; 3]).is_err());
    b.stop_recording().unwrap();
    assert!(b.wait_recording_finished(10_000));
    let s = b.recordings().unwrap().remove(0).streams.remove(0);
    assert_eq!((s.sound, s.records, s.dropped), (true, 9, 0));
    let level = b.load_series(name.clone(), s.key.clone(), 100).unwrap();
    assert!((level.values[0] + 6.02).abs() < 0.01 && level.values[1] == -120.0, "{:?}", &level.values[..2]);
    let wav = b.export_wav(name, Some(s.key), dir.path().join("out").to_string_lossy().into()).unwrap();
    assert_eq!((wav.len(), wav[0].frames, wav[0].filled_frames), (1, 3200, 320));
    let file = std::fs::read(&wav[0].path).unwrap();
    assert!(file.len() == 44 + 3200 * 4 && file[44..44 + 1280] == pcm && file[44 + 6400..44 + 7680].iter().all(|b| *b == 0));
    b.remove_sensor(mic.id).unwrap();
    assert_eq!(cb.demand.lock().unwrap().last(), Some(&(mic.id, None)), "an unplugged microphone is released");
    b.shutdown();
}

#[test]
fn mistakes_are_reported_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let (_, b) = app(dir.path());
    assert!(matches!(b.connect("nonsense".into(), vec![], vec![]), Err(SensBridgeError::Invalid { .. })));
    let unknown = "00".repeat(16);
    let e = Endpoint { host: "127.0.0.1".into(), port: 9 };
    assert!(matches!(b.connect(unknown, vec![e.clone()], vec![]), Err(SensBridgeError::NotPaired)));
    assert!(matches!(b.pair_wifi(e, "0000-0000-0000-0000".into()), Err(SensBridgeError::Network { .. } | SensBridgeError::Authentication { .. })));
    assert!(b.start_recording(RecordMode::Selected, vec![], vec![]).is_err());
    assert!(b.stop_recording().is_err());
    assert!(b.delete_recording("../state".into()).is_err());
    assert!(b.publish_f32(9, 0, 0, vec![]).is_err());
    assert!(generate_identity().unwrap().len() == 32);
}

/// Kotlin-style RFCOMM link: a plain socket behind the foreign trait.
struct SocketLink(std::net::TcpStream);
impl ByteLink for SocketLink {
    fn read(&self, max: u32) -> Result<Vec<u8>, LinkError> {
        let mut b = vec![0; max as usize];
        let n = std::io::Read::read(&mut &self.0, &mut b).map_err(|e| LinkError::Failed { reason: e.to_string() })?;
        b.truncate(n);
        Ok(b)
    }
    fn write(&self, d: Vec<u8>) -> Result<(), LinkError> {
        std::io::Write::write_all(&mut &self.0, &d).map_err(|e| LinkError::Failed { reason: e.to_string() })
    }
    fn disconnect(&self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
    fn peer(&self) -> String {
        "test".into()
    }
}
struct SocketOpener(std::net::SocketAddr);
impl LinkOpener for SocketOpener {
    fn transport(&self) -> Transport {
        Transport::BluetoothClassic
    }
    fn open_bytes(&self) -> Result<Option<Arc<dyn ByteLink>>, LinkError> {
        let s = std::net::TcpStream::connect(self.0).map_err(|e| LinkError::Failed { reason: e.to_string() })?;
        Ok(Some(Arc::new(SocketLink(s))))
    }
    fn open_packets(&self) -> Result<Option<Arc<dyn PacketLinkIo>>, LinkError> {
        Ok(None)
    }
}

#[test]
fn pairs_and_streams_over_a_link_supplied_by_the_app() {
    use sb_core::*;
    let dir = tempfile::tempdir().unwrap();
    struct Dev;
    impl NodeHandler for Dev {
        fn on_event(&self, _: Event) {}
        fn on_samples(&self, _: sb_protocol::DeviceId, _: sb_protocol::StreamId, _: &sb_protocol::SampleBatch) {}
        fn on_frame(&self, _: IncomingFrame<'_>) {}
        fn set_sensor_demand(&self, _: sb_protocol::SensorId, r: Option<f64>) -> Result<f64, String> {
            Ok(r.unwrap_or(0.0))
        }
    }
    let dev = Node::new(
        NodeConfig {
            name: "Board".into(),
            kind: sb_protocol::DeviceKind::Simulator,
            software_version: "0".into(),
            identity: Identity::generate().unwrap(),
            trust: TrustStore::open(&dir.path().join("dev.json")).unwrap(),
            recordings_dir: dir.path().join("dev"),
            recorder: Default::default(),
            storage: Arc::new(sb_recorder::DiskProbe),
            permissions: PeerPermissions { subscribe: true, ..Default::default() },
            clock: sb_protocol::ClockDomain::LinuxBoottime,
            tuning: Tuning::default(),
        },
        Arc::new(Dev),
    )
    .unwrap();
    let addr = dev.listen("127.0.0.1:0".parse().unwrap()).unwrap();
    dev.upsert_sensor(sensor().into()).unwrap();
    let code = dev.open_pairing(Duration::from_secs(60)).unwrap();

    let (cb, b) = app(&dir.path().join("phone"));
    let opener = Arc::new(SocketOpener(addr));
    let id = b.pair_bluetooth(opener.clone(), code.display().to_string()).unwrap();
    assert_eq!(id, dev.device_id().to_hex());
    b.connect(id.clone(), vec![], vec![opener]).unwrap();
    let wait = |what: &str, f: &dyn Fn() -> bool| {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(15), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait("details", &|| b.device_details(id.clone()).unwrap().is_some_and(|d| d.sensors.len() == 1));
    let p = &b.peers()[0];
    assert_eq!((p.state, p.transport), (LinkState::Connected, Some(Transport::BluetoothClassic)));
    b.subscribe_sensor(id.clone(), 1, 50.0).unwrap();
    wait("stream", &|| dev.peers()[0].outgoing.len() == 1);
    for n in 0..20u64 {
        dev.publish(sb_protocol::SensorId(1), n, 3, sb_protocol::SampleValues::F32(vec![n as f32, 1.0, 2.0])).unwrap();
    }
    wait("samples", &|| cb.samples.lock().unwrap().iter().map(|s| s.timestamps_ns.len()).sum::<usize>() == 20);
    assert_eq!(cb.samples.lock().unwrap()[0].values[..3], [0.0, 1.0, 2.0]);

    // An app that is slow to show readings must not delay the connection or
    // the recording; it only misses readings on the screen, and those are counted.
    cb.slow.store(true, std::sync::atomic::Ordering::Relaxed);
    b.start_recording(RecordMode::Downlink, vec![], vec![]).unwrap();
    for n in 20..620u64 {
        dev.publish(sb_protocol::SensorId(1), n, 3, sb_protocol::SampleValues::F32(vec![n as f32, 1.0, 2.0])).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
    let t = Instant::now();
    wait("recording", &|| b.recording_status().streams.iter().map(|s| s.records).sum::<u64>() == 600);
    assert!(t.elapsed() < Duration::from_secs(1), "recording lags {:?} behind", t.elapsed());
    std::thread::sleep(Duration::from_millis(1100));
    let rtt = b.peers()[0].rtt_ns.unwrap();
    assert!(rtt < 500_000_000, "round trip {rtt} ns");
    cb.slow.store(false, std::sync::atomic::Ordering::Relaxed);
    let shown = || cb.samples.lock().unwrap().iter().map(|s| s.timestamps_ns.len() as u64).sum::<u64>();
    wait("every reading shown or counted", &|| shown() + b.display_skipped() == 620);
    assert!(b.display_skipped() > 0);
    b.shutdown();
    dev.shutdown();
}
