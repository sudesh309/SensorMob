//! Two nodes in one process exchange simulated data over loopback, both ways
//! at once, while the "phone" records everything.
//!
//!   sb-perf [SECONDS] [--no-record] [--no-video]
//!
//! Latency runs from just before `publish` to the receiving callback, on one
//! machine and clock. Real networks, radios, sensors and encoders add to it.

use sb_core::*;
use sb_protocol::*;
use sb_recorder::{DiskProbe, Mode, RecorderConfig, Selection};
use sb_transport::{connect_tcp, Link, LinkProvider};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SENSORS: u32 = 8;
const RATE: f64 = 200.0;
const FPS: u64 = 30;
const VIDEO_BPS: u64 = 8_000_000;

#[derive(Default)]
struct Sink {
    sample_ns: Mutex<Vec<u32>>,
    frame_ns: Mutex<Vec<u32>>,
    frame_bytes: AtomicU64,
}
fn keep(v: &Mutex<Vec<u32>>, ts: u64) {
    let mut v = v.lock().unwrap();
    // Bounded, so that long runs do not measure this list.
    if v.len() < 2_000_000 {
        v.push(now_ns().saturating_sub(ts).min(u32::MAX as u64) as u32);
    }
}
impl NodeHandler for Sink {
    fn on_event(&self, _: Event) {}
    fn on_samples(&self, _: DeviceId, _: StreamId, b: &SampleBatch) {
        b.samples().iter().for_each(|s| keep(&self.sample_ns, s.timestamp_ns));
    }
    fn on_frame(&self, f: IncomingFrame<'_>) {
        keep(&self.frame_ns, f.timestamp_ns);
        self.frame_bytes.fetch_add(f.frame.data.len() as u64, Relaxed);
    }
    fn set_sensor_demand(&self, _: SensorId, r: Option<f64>) -> Result<f64, String> {
        Ok(r.unwrap_or(0.0))
    }
}

struct Tcp(SocketAddr);
impl LinkProvider for Tcp {
    fn kind(&self) -> TransportKind {
        TransportKind::Wifi
    }
    fn connect(&self) -> std::io::Result<Link> {
        connect_tcp(self.0, Duration::from_secs(3))
    }
}

fn node(dir: &std::path::Path, name: &str) -> (Arc<Node>, Arc<Sink>, SocketAddr) {
    let sink = Arc::new(Sink::default());
    let cfg = NodeConfig {
        name: name.into(),
        kind: DeviceKind::Simulator,
        software_version: "perf".into(),
        identity: Identity::generate().unwrap(),
        trust: TrustStore::open(&dir.join(format!("{name}.json"))).unwrap(),
        recordings_dir: dir.join(name),
        recorder: RecorderConfig::default(),
        storage: Arc::new(DiskProbe),
        permissions: PeerPermissions { subscribe: true, configure_sensors: true, control_recording: true },
        clock: ClockDomain::LinuxBoottime,
        tuning: Tuning::default(),
    };
    let n = Arc::new(Node::new(cfg, sink.clone()).unwrap());
    let addr = n.listen("127.0.0.1:0".parse().unwrap()).unwrap();
    for id in 1..=SENSORS {
        let d = SensorDescriptor {
            sensor_id: SensorId(id),
            kind: SensorKind::Accelerometer,
            name: format!("Simulated {id}"),
            vendor: None,
            version: None,
            unit: "m/s^2".into(),
            data_type: DataType::F32,
            channels: vec!["x".into(), "y".into(), "z".into()],
            range_min: None,
            range_max: None,
            resolution: None,
            power_ma: None,
            rates: RateSupport { min_hz: Some(1.0), max_hz: Some(1000.0), discrete_hz: vec![] },
            current_rate_hz: None,
            method: AcquisitionMethod::Simulated,
            clock: ClockDomain::LinuxBoottime,
            availability: Availability::Available,
            error: None,
            simulated: true,
        };
        n.upsert_sensor(d).unwrap();
    }
    (n, sink, addr)
}

fn wait(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(20), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// CPU seconds and resident KiB of this process.
fn usage() -> (f64, u64) {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let f: Vec<&str> = stat[stat.rfind(')').unwrap() + 2..].split(' ').collect();
    let ticks: f64 = f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap();
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let rss = status.lines().find_map(|l| l.strip_prefix("VmRSS:")).unwrap();
    (ticks / 100.0, rss.trim().trim_end_matches(" kB").trim().parse().unwrap())
}

fn show(name: &str, v: &Mutex<Vec<u32>>, sent: u64) {
    let mut v = v.lock().unwrap().clone();
    v.sort_unstable();
    if v.is_empty() {
        return println!("{name}: nothing received ({sent} sent)");
    }
    let p = |q: f64| v[((v.len() - 1) as f64 * q) as usize] as f64 / 1e6;
    println!("{name}: sent {sent}, measured {}, latency ms p50 {:.2} p95 {:.2} p99 {:.2} max {:.2}", v.len(), p(0.5), p(0.95), p(0.99), p(1.0));
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let seconds: u64 = args.iter().find_map(|a| a.parse().ok()).unwrap_or(20);
    let on = |f: &str| !args.iter().any(|a| a == f);
    let (record, video) = (on("--no-record"), on("--no-video"));

    let dir = tempfile::tempdir().unwrap();
    let (phone, phone_sink, _) = node(dir.path(), "phone");
    let (board, board_sink, addr) = node(dir.path(), "board");
    let camera = CameraDescriptor {
        camera_id: 0,
        name: "Generated bytes".into(),
        front_facing: false,
        params: VideoParams { codec: VideoCodec::H264, width: 1280, height: 720, fps: FPS as u16, bitrate_bps: VIDEO_BPS as u32 },
        hardware_encoder: None,
        clock: ClockDomain::LinuxBoottime,
        availability: Availability::Available,
        simulated: true,
    };
    phone.upsert_camera(camera).unwrap();
    phone.publish_codec_config(0, 0, &[0, 0, 0, 1, 0x67, 66, 0, 30, 1, 2, 3, 0, 0, 0, 1, 0x68, 1, 2]).unwrap();
    let code = board.open_pairing(Duration::from_secs(60)).unwrap();
    let id = phone.pair(connect_tcp(addr, Duration::from_secs(3)).unwrap(), code).unwrap();
    phone.connect(id, vec![Arc::new(Tcp(addr))]).unwrap();
    wait("connection", || phone.peers()[0].datagram_path && phone.remote_device(id).is_some_and(|d| d.info.sensors.len() == SENSORS as usize));
    for s in 1..=SENSORS {
        phone.push_stream(id, StreamId(s), Some(RATE), true).unwrap();
        phone.subscribe(id, StreamSpec::Sensor { sensor_id: SensorId(s), rate_hz: RATE }).unwrap();
    }
    if video {
        phone.push_stream(id, StreamId::for_camera(0), None, true).unwrap();
    }
    wait("streams", || board.peers()[0].outgoing.len() == SENSORS as usize && phone.peers()[0].outgoing.len() == SENSORS as usize + video as usize);
    std::thread::sleep(Duration::from_millis(500));
    if record {
        phone.start_recording(Selection::mode(Mode::Full)).unwrap();
    }

    println!("{SENSORS} sensors x {RATE} Hz x 3 values each way, video {video} ({VIDEO_BPS} bit/s up), recording {record}, {seconds} s");
    let (cpu0, _) = usage();
    let start = Instant::now();
    let (mut tick, mut frame, mut report) = (0u64, 0u64, 60);
    let mut rng = 0x9e37_79b9_7f4a_7c15u64;
    while start.elapsed() < Duration::from_secs(seconds) {
        let values = || SampleValues::F32(vec![tick as f32, 0.5, 9.81]);
        for s in 1..=SENSORS {
            phone.publish(SensorId(s), now_ns(), 3, values()).unwrap();
            board.publish(SensorId(s), now_ns(), 3, values()).unwrap();
        }
        if video && tick * FPS / RATE as u64 >= frame {
            let key = frame % FPS == 0;
            let mut data = vec![0u8; (VIDEO_BPS / 8 / FPS) as usize];
            data.chunks_exact_mut(8).for_each(|c| {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                c.copy_from_slice(&(rng | 0x0101_0101_0101_0101).to_le_bytes());
            });
            data[..5].copy_from_slice(&[0, 0, 0, 1, if key { 0x65 } else { 0x41 }]);
            phone.publish_frame(0, now_ns(), key, 0, &data).unwrap();
            frame += 1;
        }
        tick += 1;
        if start.elapsed().as_secs() >= report {
            let (cpu, rss) = usage();
            println!("t={report}s cpu={:.1}% rss={rss} KiB threads={}", (cpu - cpu0) * 100.0 / start.elapsed().as_secs_f64(), std::fs::read_dir("/proc/self/task").unwrap().count());
            report += 60;
        }
        std::thread::sleep((start + Duration::from_secs_f64(tick as f64 / RATE)).saturating_duration_since(Instant::now()));
    }
    let wall = start.elapsed().as_secs_f64();
    let (cpu1, rss) = usage();
    std::thread::sleep(Duration::from_millis(500));
    let sent = tick * SENSORS as u64;
    show("sensors phone->board", &board_sink.sample_ns, sent);
    show("sensors board->phone", &phone_sink.sample_ns, sent);
    if video {
        show("video   phone->board", &board_sink.frame_ns, frame);
        println!("video goodput {:.2} Mbit/s", board_sink.frame_bytes.load(Relaxed) as f64 * 8.0 / wall / 1e6);
    }
    println!("both nodes together: {:.1}% of one CPU, {rss} KiB resident", (cpu1 - cpu0) * 100.0 / wall);
    for (n, who) in [(&phone, "phone"), (&board, "board")] {
        let p = &n.peers()[0];
        println!("{who}: missing {}, dropped before sending {}", p.incoming.iter().map(|i| i.missing).sum::<u64>(), p.send_dropped);
    }
    if record {
        let name = phone.stop_recording().unwrap();
        assert!(phone.recorder().wait_finalized(Duration::from_secs(120)));
        let v = sb_recorder::verify_session(phone.recorder().root(), &name).unwrap();
        let m = sb_recorder::Manifest::load(&phone.recorder().root().join(&name)).unwrap();
        let sum = |f: fn(&sb_recorder::StreamRecord) -> u64| m.streams.iter().map(f).sum::<u64>();
        println!("recording: {:?}, records {} of {} offered, dropped {}, intact {}", m.status, sum(|s| s.records), 2 * sent + frame, sum(|s| s.dropped), v.is_intact());
    }
    phone.shutdown();
    board.shutdown();
}
