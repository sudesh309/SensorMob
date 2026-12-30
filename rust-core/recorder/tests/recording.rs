use sb_protocol::*;
use sb_recorder::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PHONE: DeviceId = DeviceId([1; 16]);
const PI: DeviceId = DeviceId([2; 16]);
const UNO: DeviceId = DeviceId([3; 16]);
const WAIT: Duration = Duration::from_secs(20);

struct FakeDisk(AtomicU64);
impl StorageProbe for FakeDisk {
    fn free_bytes(&self, _: &Path) -> std::io::Result<u64> {
        Ok(self.0.load(Ordering::Relaxed))
    }
}

struct Rig {
    dir: tempfile::TempDir,
    disk: Arc<FakeDisk>,
    rec: Recorder,
}

fn key(device_id: DeviceId, id: u32) -> StreamKey {
    StreamKey { device_id, stream_id: StreamId(id) }
}
fn cam(device_id: DeviceId) -> StreamKey {
    StreamKey { device_id, stream_id: StreamId::for_camera(0) }
}

fn sensor_info(device: DeviceId, kind: DeviceKind, origin: Origin, id: u32, clock: ClockDomain) -> StreamInfo {
    StreamInfo {
        key: key(device, id),
        device_name: "../../evil name".into(),
        device_kind: kind,
        origin,
        media: StreamMedia::Sensor(Box::new(SensorDescriptor {
            sensor_id: SensorId(id),
            kind: SensorKind::Accelerometer,
            name: "../Accel #1".into(),
            vendor: None,
            version: None,
            unit: "m/s^2".into(),
            data_type: DataType::F32,
            channels: vec!["x".into(), "y".into()],
            range_min: None,
            range_max: None,
            resolution: None,
            power_ma: None,
            rates: RateSupport::default(),
            current_rate_hz: None,
            method: AcquisitionMethod::Simulated,
            clock,
            availability: Availability::Active,
            error: None,
            simulated: true,
        })),
        clock,
        simulated: true,
        instance_id: 1,
    }
}

const PARAMS: VideoParams = VideoParams { codec: VideoCodec::H264, width: 320, height: 240, fps: 30, bitrate_bps: 500_000 };

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let disk = Arc::new(FakeDisk(AtomicU64::new(u64::MAX)));
    let rec = Recorder::new(dir.path().join("recordings"), PHONE, disk.clone(), Arc::new(|| 777));
    rec.describe(sensor_info(PHONE, DeviceKind::Android, Origin::Local, 1, ClockDomain::AndroidElapsedRealtime));
    rec.describe(sensor_info(PI, DeviceKind::RaspberryPi, Origin::Remote, 1, ClockDomain::LinuxBoottime));
    rec.describe(sensor_info(UNO, DeviceKind::ArduinoUnoQ, Origin::Remote, 1, ClockDomain::LinuxBoottime));
    rec.describe(sensor_info(UNO, DeviceKind::ArduinoUnoQ, Origin::Remote, 2, ClockDomain::McuUptime));
    rec.describe(StreamInfo {
        key: cam(PHONE),
        device_name: "phone".into(),
        device_kind: DeviceKind::Android,
        origin: Origin::Local,
        media: StreamMedia::Video(PARAMS),
        clock: ClockDomain::AndroidElapsedRealtime,
        simulated: true,
        instance_id: 1,
    });
    Rig { dir, disk, rec }
}

fn config() -> RecorderConfig {
    RecorderConfig { min_free_bytes: 1000, sync_interval_ms: 50, ..Default::default() }
}
fn sample(seq: u64) -> Sample {
    Sample { sequence: seq, timestamp_ns: 5_000_000 * seq + 123, accuracy: 3, values: SampleValues::F32(vec![seq as f32, -1.0]) }
}

impl Rig {
    fn root(&self) -> PathBuf {
        self.dir.path().join("recordings")
    }
    fn start(&self, s: Selection) -> String {
        self.rec.start(s, config()).unwrap()
    }
    fn finish(&self) -> Manifest {
        let n = self.rec.stop().unwrap();
        assert!(self.rec.wait_finalized(WAIT));
        let v = verify_session(&self.root(), &n).unwrap();
        assert!(v.is_intact(), "{v:?}");
        Manifest::load(&self.root().join(n)).unwrap()
    }
    fn offer_everything(&self, seqs: std::ops::Range<u64>) {
        for s in seqs {
            for k in [key(PHONE, 1), key(PI, 1), key(UNO, 1), key(UNO, 2)] {
                self.rec.offer_sample(k, &sample(s));
            }
        }
    }
}

fn recorded(m: &Manifest) -> Vec<StreamKey> {
    m.streams.iter().map(|s| s.info.key).collect()
}

/// Test 15: with recording off nothing is persisted, not even a directory.
#[test]
fn off_by_default_and_leaves_no_trace() {
    let r = rig();
    r.offer_everything(0..100);
    assert_eq!(r.rec.offer_sample(key(PHONE, 1), &sample(0)), Offer::Ignored);
    assert_eq!(r.rec.offer_frame(cam(PHONE), 0, 0, true, b"img"), Offer::Ignored);
    assert_eq!(r.rec.status().state, RecorderState::Off);
    assert_eq!(std::fs::read_dir(r.dir.path()).unwrap().count(), 0);
    // And after a session, new data must not leak into the finished one.
    r.start(Selection::mode(Mode::Full));
    r.offer_everything(0..10);
    let n = r.rec.stop().unwrap();
    assert_eq!(r.rec.offer_sample(key(PHONE, 1), &sample(10)), Offer::Ignored);
    assert!(r.rec.wait_finalized(WAIT));
    let m = Manifest::load(&r.root().join(n)).unwrap();
    assert!(m.streams.iter().all(|s| s.records == 10));
}

#[test]
fn records_every_sample_with_original_timestamps() {
    let r = rig();
    r.start(Selection::mode(Mode::Full));
    r.offer_everything(5..1005);
    let m = r.finish();
    assert_eq!(m.status, SessionStatus::Complete);
    assert_eq!(m.started_monotonic_ns, 777);
    assert_eq!(m.streams.len(), 4);
    for s in &m.streams {
        assert_eq!((s.records, s.missing, s.dropped), (1000, 0, 0));
        assert_eq!((s.first_sequence, s.last_sequence), (Some(5), Some(1004)));
        let f = std::fs::File::open(r.root().join(&m.session).join(&s.files[0].path)).unwrap();
        let mut c = container::ContainerReader::open(f).unwrap();
        let mut got = vec![];
        while let Some(ch) = c.next_chunk().unwrap() {
            got.extend(ch.decode_samples().unwrap().into_samples());
        }
        assert_eq!(got, (5..1005).map(sample).collect::<Vec<_>>());
    }
    let paths: Vec<_> = m.streams.iter().map(|s| s.files[0].path.clone()).collect();
    assert!(paths[0].starts_with("devices/android/01010101/sensors/sensor_00001_accel_1.sbr"), "{paths:?}");
    assert!(paths[1].starts_with("devices/raspberry_pi/02020202/sensors/"));
    assert!(paths[2].starts_with("devices/arduino_uno_q/03030303/linux_sensors/"));
    assert!(paths[3].starts_with("devices/arduino_uno_q/03030303/stm32_sensors/"));
}

#[test]
fn modes_select_the_right_streams() {
    let r = rig();
    let h = h264();
    let run = |sel: Selection| {
        r.start(sel);
        r.offer_everything(0..3);
        offer_video(&r, &h, 0);
        recorded(&r.finish())
    };
    let (p, c, pi, u1, u2) = (key(PHONE, 1), cam(PHONE), key(PI, 1), key(UNO, 1), key(UNO, 2));
    assert_eq!(run(Selection::mode(Mode::Uplink)), [p, c]);
    assert_eq!(run(Selection::mode(Mode::Downlink)), [pi, u1, u2]);
    assert_eq!(run(Selection::mode(Mode::Bidirectional)), [p, c, pi, u1, u2]);
    assert_eq!(run(Selection::mode(Mode::SensorOnly)), [p, pi, u1, u2]);
    assert_eq!(run(Selection::mode(Mode::CameraOnly)), [c]);
    let sel = |d: &[DeviceId], s: &[StreamKey], mode| Selection { mode, devices: d.iter().copied().collect(), streams: s.iter().copied().collect() };
    assert_eq!(run(sel(&[UNO], &[], Mode::Selected)), [u1, u2]);
    assert_eq!(run(sel(&[], &[u2, p], Mode::Selected)), [p, u2]);
    assert_eq!(run(sel(&[], &[], Mode::Selected)), []);
    assert_eq!(run(sel(&[PHONE], &[], Mode::SensorOnly)), [p], "narrowing a mode");
}

#[test]
fn restart_creates_a_second_session_without_losing_samples() {
    let r = rig();
    let a = r.start(Selection::mode(Mode::Full));
    assert!(matches!(r.rec.start(Selection::mode(Mode::Full), config()), Err(RecorderError::AlreadyRecording)));
    r.offer_everything(0..50);
    let b = r.rec.restart().unwrap();
    assert_ne!(a, b);
    r.offer_everything(50..80);
    let second = r.finish();
    let first = Manifest::load(&r.root().join(&a)).unwrap();
    for (x, y) in first.streams.iter().zip(&second.streams) {
        assert_eq!((x.records, y.records), (50, 30));
        assert_eq!(x.last_sequence.unwrap() + 1, y.first_sequence.unwrap());
    }
    assert_eq!(list_sessions(&r.root()).unwrap().iter().map(|s| s.name.clone()).collect::<Vec<_>>(), [b, a]);
}

#[test]
fn network_loss_is_reported_as_missing() {
    let r = rig();
    r.start(Selection::mode(Mode::Full));
    for s in (0..10).chain(15..20) {
        r.rec.offer_sample(key(PI, 1), &sample(s));
    }
    r.rec.offer_sample(key(PI, 1), &sample(3)); // duplicate after reconnect
    let m = r.finish();
    assert_eq!((m.streams[0].records, m.streams[0].missing, m.streams[0].dropped), (15, 5, 0));
}

#[test]
fn producer_restart_is_not_mistaken_for_old_data() {
    let r = rig();
    r.start(Selection::mode(Mode::Full));
    let mut info = sensor_info(PI, DeviceKind::RaspberryPi, Origin::Remote, 1, ClockDomain::LinuxBoottime);
    (0..500).for_each(|s| assert_eq!(r.rec.offer_sample(info.key, &sample(s)), Offer::Accepted));
    info.instance_id = 2;
    r.rec.describe(info);
    (0..20).for_each(|s| assert_eq!(r.rec.offer_sample(key(PI, 1), &sample(s)), Offer::Accepted));
    let m = r.finish();
    assert_eq!((m.streams[0].records, m.streams[0].missing), (520, 0));
}

#[test]
fn queue_overflow_never_blocks_and_is_reported() {
    let r = rig();
    r.rec.start(Selection::mode(Mode::Full), RecorderConfig { queue_items: 1, ..config() }).unwrap();
    let t = Instant::now();
    let dropped = (0..20_000).filter(|s| r.rec.offer_sample(key(PHONE, 1), &sample(*s)) == Offer::Dropped).count() as u64;
    assert!(t.elapsed() < Duration::from_secs(5), "offering must not wait for the disk");
    assert!(dropped > 0);
    let m = r.finish();
    assert_eq!(m.streams[0].dropped, dropped);
    assert_eq!(m.streams[0].records + dropped, 20_000);
    assert_eq!(m.status, SessionStatus::CompleteWithErrors, "loss must not be reported as success");
}

#[test]
fn disk_full_stops_recording_cleanly() {
    let r = rig();
    let n = r.start(Selection::mode(Mode::Full));
    r.offer_everything(0..100);
    r.disk.0.store(10, Ordering::Relaxed);
    let t = Instant::now();
    while r.rec.status().outcome.is_none() {
        assert!(t.elapsed() < WAIT);
        std::thread::sleep(Duration::from_millis(10));
    }
    let s = r.rec.status();
    assert_eq!((s.state, s.outcome), (RecorderState::Failed, Some(SessionStatus::StoppedStorageLow)));
    assert!(s.error.unwrap().contains("storage low"));
    assert_eq!(r.rec.offer_sample(key(PHONE, 1), &sample(100)), Offer::Ignored);
    assert!(verify_session(&r.root(), &n).unwrap().is_intact());
    assert!(Manifest::load(&r.root().join(&n)).unwrap().streams.iter().all(|s| s.records == 100));
    assert!(matches!(r.rec.start(Selection::mode(Mode::Full), config()), Err(RecorderError::StorageLow { .. })));
    r.disk.0.store(u64::MAX, Ordering::Relaxed);
    r.start(Selection::mode(Mode::Full));
    r.offer_everything(0..1);
    assert_eq!(r.finish().status, SessionStatus::Complete);
}

#[test]
fn degrade_policy_sacrifices_video_before_sensors() {
    let r = rig();
    let h = h264();
    r.rec.start(Selection::mode(Mode::Full), RecorderConfig { storage_policy: StoragePolicy::DropVideoFirst, ..config() }).unwrap();
    r.disk.0.store(700, Ordering::Relaxed);
    let t = Instant::now();
    while !r.rec.status().video_suspended {
        assert!(t.elapsed() < WAIT);
        std::thread::sleep(Duration::from_millis(10));
    }
    offer_video(&r, &h, 0);
    r.offer_everything(0..10);
    let m = r.finish();
    assert_eq!(m.streams.iter().filter(|s| !s.info.is_video()).map(|s| s.records).sum::<u64>(), 40);
    assert!(m.streams.iter().filter(|s| s.info.is_video()).all(|s| s.records == 0 && s.dropped > 0));
}

/// A real write failure (not a simulated low-space warning): one stream's
/// directory is replaced by a file, so opening it fails.
#[test]
fn one_failing_stream_does_not_take_down_the_others() {
    let r = rig();
    let n = r.start(Selection::mode(Mode::Full));
    let blocked = r.root().join(&n).join("devices/raspberry_pi");
    std::fs::write(&blocked, b"").unwrap();
    r.offer_everything(0..100);
    r.rec.stop().unwrap();
    assert!(r.rec.wait_finalized(WAIT));
    let m = Manifest::load(&r.root().join(&n)).unwrap();
    assert_eq!(m.status, SessionStatus::CompleteWithErrors);
    for s in &m.streams {
        if s.info.key.device_id == PI {
            assert!(s.error.is_some());
            assert_eq!((s.records, s.dropped), (0, 100));
        } else {
            assert_eq!((s.records, s.dropped), (100, 0));
        }
    }
}

// ---- video -----------------------------------------------------------------

struct Clip {
    config: Vec<u8>,
    frames: Vec<(bool, Vec<u8>)>,
}

/// Real H.264 from ffmpeg, split into access units.
fn h264() -> Clip {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i", "testsrc=s=320x240:r=30:d=3", "-c:v", "libx264", "-profile:v", "baseline"])
        .args(["-bf", "0", "-g", "30", "-x264-params", "aud=1:slices=1:scenecut=0", "-pix_fmt", "yuv420p", "-f", "h264", "-"])
        .output()
        .expect("ffmpeg is required for video tests");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let (mut config, mut frames) = (vec![], Vec::<(bool, Vec<u8>)>::new());
    let with_start = |n: &[u8]| [&[0, 0, 0, 1], n].concat();
    for nal in fmp4::split_annex_b(&out.stdout) {
        match nal[0] & 0x1f {
            7 | 8 if config.len() < 100 && frames.is_empty() => config.extend(with_start(nal)),
            1 | 5 => frames.push((nal[0] & 0x1f == 5, with_start(nal))),
            _ => {}
        }
    }
    assert_eq!(frames.len(), 90);
    Clip { config, frames }
}

fn offer_video(r: &Rig, c: &Clip, first: u64) {
    r.rec.offer_video_config(cam(PHONE), PARAMS, 90, &c.config);
    for (i, (k, d)) in c.frames.iter().enumerate() {
        let seq = first + i as u64;
        r.rec.offer_frame(cam(PHONE), seq, 1_000_000_000 + seq * 33_333_333, *k, d);
    }
}

fn probe(path: &Path) -> serde_json::Value {
    let o = Command::new("ffprobe")
        .args(["-v", "error", "-count_frames", "-show_streams", "-show_format", "-of", "json"])
        .arg(path)
        .output()
        .unwrap();
    assert!(o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn video_is_a_decodable_mp4_with_a_frame_index() {
    let r = rig();
    r.start(Selection::mode(Mode::CameraOnly));
    offer_video(&r, &h264(), 0);
    let m = r.finish();
    let s = &m.streams[0];
    assert_eq!((s.records, s.skipped_before_keyframe, s.files.len()), (90, 0, 1));
    let dir = r.root().join(&m.session);
    let p = probe(&dir.join(&s.files[0].path));
    let v = &p["streams"][0];
    assert_eq!((v["codec_name"].as_str(), v["width"].as_u64(), v["nb_read_frames"].as_str()), (Some("h264"), Some(320), Some("90")));
    let d: f64 = p["format"]["duration"].as_str().unwrap().parse().unwrap();
    assert!((d - 3.0).abs() < 0.05, "duration {d}");
    let idx = std::fs::read_dir(dir.join("indexes")).unwrap().next().unwrap().unwrap().path();
    let mut c = container::ContainerReader::open(std::fs::File::open(idx).unwrap()).unwrap();
    let mut e = vec![];
    while let Some(ch) = c.next_chunk().unwrap() {
        e.extend(ch.decode_frames().unwrap());
    }
    assert_eq!(e.len(), 90);
    assert_eq!(e[1].timestamp_ns, 1_000_000_000 + 33_333_333, "original timestamps are kept to the nanosecond");
}

/// Recording switched on mid-stream, then a lost frame: both must wait for a
/// keyframe and ask for one, and the file must stay decodable.
#[test]
fn video_starts_and_resumes_at_keyframes() {
    let r = rig();
    let c = h264();
    let feed = |range: std::ops::Range<usize>| {
        for i in range {
            r.rec.offer_frame(cam(PHONE), i as u64, i as u64 * 33_333_333, c.frames[i].0, &c.frames[i].1);
        }
    };
    r.rec.offer_video_config(cam(PHONE), PARAMS, 0, &c.config); // before recording
    r.start(Selection::mode(Mode::CameraOnly));
    assert_eq!(r.rec.take_keyframe_requests(), [cam(PHONE)]);
    feed(10..40); // keyframe at 30
    feed(41..90); // 40 lost; next keyframe at 60
    let m = r.finish();
    let s = &m.streams[0];
    assert_eq!((s.records, s.skipped_before_keyframe, s.missing), (10 + 30, 20 + 19, 1));
    let p = probe(&r.root().join(&m.session).join(&s.files[0].path));
    assert_eq!(p["streams"][0]["nb_read_frames"], "40");
}

#[test]
fn changed_codec_parameters_start_a_new_segment() {
    let r = rig();
    let c = h264();
    r.start(Selection::mode(Mode::CameraOnly));
    offer_video(&r, &c, 0);
    r.rec.offer_video_config(cam(PHONE), VideoParams { fps: 15, ..PARAMS }, 90, &c.config);
    for (i, (k, d)) in c.frames.iter().enumerate() {
        r.rec.offer_frame(cam(PHONE), 90 + i as u64, 9_000_000_000 + i as u64 * 33_333_333, *k, d);
    }
    let m = r.finish();
    assert_eq!(m.streams[0].files.len(), 2);
    for f in &m.streams[0].files {
        assert_eq!(probe(&r.root().join(&m.session).join(&f.path))["streams"][0]["nb_read_frames"], "90");
    }
}

#[test]
fn platform_muxed_video_is_indexed_and_checksummed() {
    let r = rig();
    r.rec.start(Selection::mode(Mode::CameraOnly), RecorderConfig { external_local_video: true, ..config() }).unwrap();
    let path = r.rec.external_video_path(cam(PHONE)).unwrap();
    std::fs::write(&path, [&[0, 0, 0, 8][..], b"moov"].concat()).unwrap();
    for i in 0..5 {
        r.rec.offer_frame(cam(PHONE), i, i, i == 0, b"x");
    }
    let m = r.finish();
    assert_eq!((m.streams[0].records, m.streams[0].files.len()), (5, 1));
    assert!(m.streams[0].files[0].path.ends_with("camera/camera_0_000.mp4"));
}

// ---- crash recovery and integrity -------------------------------------------

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let t = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &t);
        } else {
            std::fs::copy(e.path(), t).unwrap();
        }
    }
}

fn find(dir: &Path, suffix: &str) -> PathBuf {
    fn go(d: &Path, s: &str) -> Option<PathBuf> {
        std::fs::read_dir(d).unwrap().flatten().find_map(|e| {
            if e.file_type().unwrap().is_dir() { go(&e.path(), s) } else { e.path().to_str()?.ends_with(s).then(|| e.path()) }
        })
    }
    go(dir, suffix).unwrap()
}

/// Snapshot the files of a live session (what a power cut leaves behind), cut
/// them at arbitrary points, and recover.
#[test]
fn interrupted_session_is_recovered_up_to_the_damage() {
    let r = rig();
    let c = h264();
    let n = r.start(Selection::mode(Mode::Full));
    r.offer_everything(0..1000);
    offer_video(&r, &c, 0);
    std::thread::sleep(Duration::from_millis(1800)); // let flush and sync happen
    let crash = tempfile::tempdir().unwrap();
    copy_tree(&r.root(), crash.path());
    r.finish();

    assert!(!verify_session(crash.path(), &n).unwrap().is_intact(), "unfinalized sessions must not pass");
    let sess = crash.path().join(&n);
    for suffix in ["accel_1.sbr", ".mp4"] {
        let f = std::fs::OpenOptions::new().write(true).open(find(&sess.join("devices"), suffix)).unwrap();
        let len = f.metadata().unwrap().len();
        f.set_len(len - 37).unwrap();
    }
    assert_eq!(recover_sessions(crash.path(), Some(&n)).unwrap(), Vec::<String>::new(), "active session is left alone");
    assert_eq!(recover_sessions(crash.path(), None).unwrap(), std::slice::from_ref(&n));
    let v = verify_session(crash.path(), &n).unwrap();
    assert!(v.is_intact(), "{v:?}");
    let m = Manifest::load(&sess).unwrap();
    assert_eq!(m.status, SessionStatus::Recovered);
    assert_eq!(m.streams.len(), 5);
    for s in m.streams.iter().filter(|s| !s.info.is_video()) {
        assert!((700..=1000).contains(&s.records), "{}", s.records);
        assert_eq!(s.first_sequence, Some(0));
    }
    let vid = m.streams.iter().find(|s| s.info.is_video()).unwrap();
    let frames: u32 = probe(&sess.join(&vid.files[0].path))["streams"][0]["nb_read_frames"].as_str().unwrap().parse().unwrap();
    assert!(frames >= 30, "{frames}");
    assert!(std::fs::read_dir(sess.join("recovery")).unwrap().count() >= 2, "damaged tails are preserved");
    assert!(recover_sessions(crash.path(), None).unwrap().is_empty(), "recovery is idempotent");
}

#[test]
fn verification_detects_every_kind_of_damage() {
    let r = rig();
    let n = r.start(Selection::mode(Mode::Full));
    r.offer_everything(0..100);
    r.finish();
    let dir = r.root().join(&n);
    let f = find(&dir.join("devices"), ".sbr");
    let good = std::fs::read(&f).unwrap();
    let mut bad = good.clone();
    let at = bad.len() / 2;
    bad[at] ^= 1;
    std::fs::write(&f, &bad).unwrap();
    assert!(!verify_session(&r.root(), &n).unwrap().is_intact());
    std::fs::remove_file(&f).unwrap();
    assert!(!verify_session(&r.root(), &n).unwrap().is_intact());
    std::fs::write(&f, &good).unwrap();
    assert!(verify_session(&r.root(), &n).unwrap().is_intact());
    for evil in ["../x", "session_2026_001/../..", "session_2026_", "/etc", "session_a_b"] {
        assert!(matches!(verify_session(&r.root(), evil), Err(RecorderError::InvalidSession)), "{evil}");
        assert!(delete_session(&r.root(), evil, None).is_err());
    }
    assert!(matches!(delete_session(&r.root(), &n, Some(&n)), Err(RecorderError::InUse)));
    delete_session(&r.root(), &n, None).unwrap();
    assert!(list_sessions(&r.root()).unwrap().is_empty());
}

#[test]
fn export_to_csv_and_charts() {
    let dir = tempfile::tempdir().unwrap();
    let rec = Recorder::new(dir.path().into(), PHONE, Arc::new(DiskProbe), Arc::new(|| 0));
    let mut info = sensor_info(PI, DeviceKind::RaspberryPi, Origin::Remote, 1, ClockDomain::LinuxBoottime);
    let StreamMedia::Sensor(d) = &mut info.media else { unreachable!() };
    d.channels = vec!["=HYPERLINK(\"x\")".into(), "y".into()];
    rec.describe(info);
    let name = rec.start(Selection::mode(Mode::Full), RecorderConfig { min_free_bytes: 0, ..Default::default() }).unwrap();
    for n in 0..1000u64 {
        let s = Sample { sequence: n, timestamp_ns: 5000 + n, accuracy: 3, values: SampleValues::F32(vec![0.1, n as f32]) };
        assert_eq!(rec.offer_sample(key(PI, 1), &s), Offer::Accepted);
    }
    let clock = manifest::ClockRecord { device_id: PI, domain: ClockDomain::LinuxBoottime, offset_ns: 6000, uncertainty_ns: 1, drift_ppm: None, measured_at_ns: 0 };
    rec.set_clocks(vec![clock]);
    rec.stop().unwrap();
    assert!(rec.wait_finalized(WAIT));
    let out = tempfile::tempdir().unwrap();
    let files = export_csv(dir.path(), &name, out.path()).unwrap();
    let text = std::fs::read_to_string(&files[0]).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines[0], "sequence,timestamp_ns,recorder_time_ns,accuracy,\"'=HYPERLINK(\"\"x\"\") [m/s^2]\",\"y [m/s^2]\"");
    assert_eq!((lines[1], lines[1000], lines.len()), ("0,5000,-1000,3,0.1,0", "999,5999,-1,3,0.1,999", 1001));
    let c = load_series(dir.path(), &name, key(PI, 1), 100).unwrap();
    assert_eq!((c.len(), c[1].sequence), (100, 10));
    assert!(load_series(dir.path(), &name, key(PI, 2), 100).is_err());
    assert!(export_csv(dir.path(), "../x", out.path()).is_err());
}

const RATE: u32 = 16_000;
const FRAMES: u64 = 320;

fn microphone_info(channels: usize) -> StreamInfo {
    let mut i = sensor_info(PHONE, DeviceKind::Android, Origin::Local, 9, ClockDomain::AndroidElapsedRealtime);
    let StreamMedia::Sensor(d) = &mut i.media else { unreachable!() };
    d.kind = SensorKind::Microphone;
    d.data_type = DataType::I16;
    d.channels = (0..channels).map(|c| format!("{c}")).collect();
    d.rates.discrete_hz = vec![RATE as f64];
    i
}

/// Value of a frame, different for every position and channel.
fn tone(frame: u64, ch: u64) -> i16 {
    (frame * (2 + ch) % 20_011) as i16
}

/// The n-th block of 20 ms, stereo.
fn block(take: u32, n: u64) -> Arc<Vec<u8>> {
    let pcm = (n * FRAMES..(n + 1) * FRAMES).flat_map(|f| [tone(f, 0), tone(f, 1)]).collect();
    Arc::new(SoundBlock { rate_hz: RATE, channels: 2, take, first_frame: n * FRAMES, pcm }.encode())
}

/// Rate, channels and values of a WAV file, read by the rules of the format.
fn read_wav(p: &Path) -> (u32, u16, Vec<i16>) {
    let b = std::fs::read(p).unwrap();
    let u32_at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    assert_eq!((&b[..4], &b[8..16], &b[36..40]), (&b"RIFF"[..], &b"WAVEfmt "[..], &b"data"[..]));
    assert_eq!((u32_at(4) as usize + 8, u32_at(40) as usize + 44), (b.len(), b.len()), "sizes in the header");
    let ch = u16::from_le_bytes([b[22], b[23]]);
    assert_eq!((b[20], u32_at(28), b[32], b[34]), (1, u32_at(24) * ch as u32 * 2, ch as u8 * 2, 16));
    (u32_at(24), ch, b[44..].as_chunks::<2>().0.iter().map(|x| i16::from_le_bytes(*x)).collect())
}

#[test]
fn sound_is_stored_and_exported_bit_by_bit() {
    let r = rig();
    r.rec.describe(microphone_info(2));
    let n = r.start(Selection::mode(Mode::Full));
    let k = key(PHONE, 9);
    // Block 5 is lost, 8 arrives late, and the microphone is restarted once.
    for i in [0, 1, 2, 3, 4, 6, 7, 9, 8, 10] {
        assert_eq!(r.rec.offer_sound(k, i, i * 20_000_000, &block(1, i)), Offer::Accepted);
    }
    r.rec.offer_sound(k, 10, 200_000_000, &block(1, 10)); // a duplicate
    for i in 0..3 {
        r.rec.offer_sound(k, 11 + i, 900_000_000 + i * 20_000_000, &block(2, i));
    }
    let m = r.finish();
    let s = &m.streams[0];
    assert_eq!((s.records, s.missing, s.dropped, s.format_version), (13, 1, 0, 2));
    assert!(s.files[0].path.starts_with("devices/android/") && s.files[0].path.contains("/microphone/sound_00009_"), "{}", s.files[0].path);

    let out = r.dir.path().join("wav");
    let v = export_wav(&r.root(), &n, None, &out).unwrap();
    assert_eq!(v.len(), 2, "one file per start");
    assert_eq!((v[0].frames, v[0].filled_frames, v[0].started_ns), (11 * FRAMES, FRAMES, 0));
    assert_eq!((v[1].frames, v[1].filled_frames, v[1].started_ns), (3 * FRAMES, 0, 900_000_000));
    let (rate, ch, pcm) = read_wav(&v[0].path);
    assert_eq!((rate, ch), (RATE, 2));
    for f in 0..11 * FRAMES {
        let want = if f / FRAMES == 5 { [0, 0] } else { [tone(f, 0), tone(f, 1)] };
        assert_eq!(pcm[f as usize * 2..][..2], want, "frame {f}");
    }

    assert!(export_wav(&r.root(), &n, Some(key(PI, 1)), &out).unwrap().is_empty());
    assert!(export_csv(&r.root(), &n, &out).unwrap().is_empty(), "sound is not a table");
}

#[test]
fn long_gaps_and_restarts_of_the_source_begin_a_new_file() {
    let r = rig();
    r.rec.describe(microphone_info(2));
    let n = r.start(Selection::mode(Mode::Full));
    let k = key(PHONE, 9);
    let hour = 3600 * 50;
    r.rec.offer_sound(k, 1000, 0, &block(1, 0));
    r.rec.offer_sound(k, 1001, 1, &block(1, hour));
    // The app was restarted: numbers and takes begin again.
    r.rec.describe(StreamInfo { instance_id: 2, ..microphone_info(2) });
    r.rec.offer_sound(k, 0, 2, &block(1, 0));
    r.rec.offer_sound(k, 1, 3, &block(1, 1));
    r.finish();
    let v = export_wav(&r.root(), &n, Some(k), &r.dir.path().join("wav")).unwrap();
    assert_eq!(v.iter().map(|f| (f.frames, f.filled_frames)).collect::<Vec<_>>(), [(FRAMES, 0), (FRAMES, 0), (2 * FRAMES, 0)]);
}

#[test]
fn levels_are_relative_to_full_scale() {
    let r = rig();
    r.rec.describe(microphone_info(2));
    let n = r.start(Selection::mode(Mode::Full));
    for i in 0..10u64 {
        // Left: a full-scale square wave, right: silence, then half of it.
        let pcm = (0..FRAMES).flat_map(|f| [if f % 2 == 0 { i16::MIN } else { i16::MAX }, if i < 5 { 0 } else { 16_384 }]).collect();
        let b = SoundBlock { rate_hz: RATE, channels: 2, take: 1, first_frame: i * FRAMES, pcm };
        r.rec.offer_sound(key(PHONE, 9), i, i, &Arc::new(b.encode()));
    }
    r.finish();
    let v = load_series(&r.root(), &n, key(PHONE, 9), 2).unwrap();
    let db: Vec<_> = v.iter().map(|s| s.values.to_f64()).collect();
    assert_eq!(db.len(), 2);
    assert!(db.iter().all(|x| x[0].abs() < 0.01), "{db:?}");
    assert!(db[0][1] == -120.0 && (db[1][1] + 6.02).abs() < 0.01, "{db:?}");
}

#[test]
fn interrupted_sound_is_recovered() {
    let r = rig();
    r.rec.describe(microphone_info(2));
    let n = r.start(Selection::mode(Mode::Full));
    for i in 0..100 {
        r.rec.offer_sound(key(PHONE, 9), i, i * 20_000_000, &block(1, i));
    }
    std::thread::sleep(Duration::from_millis(700));
    // The copy looks like the disk after a crash; the tail is damaged.
    let crashed = r.dir.path().join("crashed");
    copy_tree(&r.root(), &crashed);
    let f = find(&crashed, ".sbr");
    let data = std::fs::read(&f).unwrap();
    std::fs::write(&f, &data[..data.len() - 7]).unwrap();
    assert_eq!(recover_sessions(&crashed, None).unwrap(), std::slice::from_ref(&n));
    let v = verify_session(&crashed, &n).unwrap();
    assert!(v.is_intact(), "{v:?}");
    let m = Manifest::load(&crashed.join(&n)).unwrap();
    assert_eq!((m.streams[0].records, m.streams[0].format_version), (99, 2));
    assert_eq!(export_wav(&crashed, &n, None, &r.dir.path().join("wav")).unwrap()[0].frames, 99 * FRAMES);
}

/// Recordings made before sound existed must stay readable.
#[test]
fn version_1_recordings_are_still_read() {
    let r = rig();
    let n = r.start(Selection::mode(Mode::Uplink));
    r.offer_everything(0..10);
    let m = r.finish();
    assert_eq!(m.streams[0].format_version, 1, "sensor files do not change");
    let file = std::fs::read(r.root().join(&n).join(&m.streams[0].files[0].path)).unwrap();
    assert_eq!(&file[..8], b"SBREC\0\0\x01");
    let p = r.root().join(&n).join("manifest.json");
    let text = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, text.replacen("\"version\": 2", "\"version\": 1", 1)).unwrap();
    assert_eq!(Manifest::load(&r.root().join(&n)).unwrap().version, 1);
    assert_eq!(load_series(&r.root(), &n, key(PHONE, 1), 100).unwrap().len(), 10);
    std::fs::write(&p, text.replacen("\"version\": 2", "\"version\": 3", 1)).unwrap();
    assert!(Manifest::load(&r.root().join(&n)).is_err());
}
