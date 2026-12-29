//! The bridge against raw sockets and both shipped clients. Simulated data.

use sb_protocol::*;
use sb_sensor_bridge::*;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Entry {
    desc: Option<SensorDescriptor>,
    control: Option<RateControl>,
    status: Option<(Status, Option<String>)>,
    data: Vec<(u64, i8, SampleValues)>,
}
#[derive(Default)]
struct Host(Mutex<BTreeMap<String, Entry>>);

impl BridgeHost for Host {
    type Sensor = String;
    fn register(&self, key: &str, d: SensorDescriptor, control: RateControl) -> Result<(SensorId, String), String> {
        let mut m = self.0.lock().unwrap();
        let e = m.entry(key.into()).or_default();
        (e.desc, e.control, e.status) = (Some(d), Some(control), None);
        Ok((SensorId(7), key.into()))
    }
    fn publish(&self, s: &String, t: u64, a: i8, v: SampleValues) -> Result<(), String> {
        self.0.lock().unwrap().get_mut(s).unwrap().data.push((t, a, v));
        Ok(())
    }
    fn set_status(&self, s: &String, st: Status, m: Option<String>) {
        if let Some(e) = self.0.lock().unwrap().get_mut(s) {
            e.status = Some((st, m));
        }
    }
    fn remove(&self, s: String) {
        self.0.lock().unwrap().remove(&s);
    }
    fn now_ns(&self) -> u64 {
        1_000_000_000_000_000_000 // far ahead of any boottime
    }
}
impl Host {
    fn with<T>(&self, k: &str, f: impl FnOnce(&Entry) -> T) -> Option<T> {
        self.0.lock().unwrap().get(k).map(f)
    }
    fn set_rate(&self, k: &str, r: Option<f64>) -> Result<f64, String> {
        let c = self.with(k, |e| e.control.clone().unwrap()).unwrap();
        c(r)
    }
    fn count(&self, k: &str) -> usize {
        self.with(k, |e| e.data.len()).unwrap_or(0)
    }
}

fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(15), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Rig {
    host: Arc<Host>,
    server: Option<BridgeServer>,
    path: PathBuf,
    _dir: tempfile::TempDir,
}
fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.sock");
    let host = Arc::new(Host::default());
    let server = Some(BridgeServer::start(&path, 0o660, host.clone()).unwrap());
    Rig { host, server, path, _dir: dir }
}

struct Raw(BufReader<UnixStream>);
impl Raw {
    fn open(p: &Path, hello: &str) -> Self {
        let s = UnixStream::connect(p).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r = Self(BufReader::new(s));
        r.send(hello);
        r
    }
    fn producer(p: &Path) -> Self {
        let mut r = Self::open(p, r#"{"type":"hello","version":1,"name":"raw"}"#);
        assert_eq!(r.recv(), r#"{"type":"welcome","version":1}"#);
        r
    }
    fn send(&mut self, l: &str) {
        writeln!(self.0.get_mut(), "{l}").unwrap();
    }
    fn recv(&mut self) -> String {
        let mut s = String::new();
        self.0.read_line(&mut s).unwrap();
        s.trim_end().into()
    }
}
const REG: &str = r#"{"type":"register","sensor":"t","kind":"temperature","name":"T","unit":"degC","channels":["value"],"data_type":"f64","max_rate_hz":10}"#;

#[test]
fn a_producer_registers_is_configured_and_delivers() {
    let r = rig();
    let mut p = Raw::producer(&r.path);
    p.send(REG);
    assert_eq!(p.recv(), r#"{"type":"registered","sensor":"t","sensor_id":7}"#);
    let k = "ext/raw/t";
    r.host.with(k, |e| {
        let d = e.desc.as_ref().unwrap();
        assert_eq!((&d.kind, d.method, d.simulated, d.range_min), (&SensorKind::Temperature, AcquisitionMethod::ExternalProducer, false, None));
    });
    assert_eq!(r.host.set_rate(k, Some(50.0)).unwrap(), 10.0, "clamped to what the producer declared");
    assert_eq!(p.recv(), r#"{"type":"configure","sensor":"t","rate_hz":10.0}"#);
    p.send(r#"{"type":"data","sensor":"t","t_ns":123456789012345678,"accuracy":3,"values":[21.5]}"#);
    wait("data", || r.host.count(k) == 1);
    r.host.with(k, |e| assert_eq!(e.data[0], (123456789012345678, 3, SampleValues::F64(vec![21.5]))));
    p.send(r#"{"type":"health","sensor":"t","status":"faulted","message":"probe open"}"#);
    wait("fault", || r.host.with(k, |e| e.status == Some((Status::Faulted, Some("probe open".into())))).unwrap());
    p.send(r#"{"type":"bye"}"#);
    wait("graceful removal", || r.host.with(k, |_| ()).is_none());
}

#[test]
fn a_crashed_producer_leaves_its_sensor_unavailable_and_may_return() {
    let r = rig();
    let mut p = Raw::producer(&r.path);
    p.send(REG);
    p.recv();
    drop(p);
    let status = || r.host.with("ext/raw/t", |e| e.status.clone().map(|s| s.0)).unwrap();
    wait("unavailable", || status() == Some(Status::Unavailable));
    assert!(r.host.set_rate("ext/raw/t", Some(1.0)).is_err());
    let mut p = Raw::producer(&r.path);
    p.send(REG);
    p.recv();
    assert_eq!(status(), None);
}

#[test]
fn bad_input_is_answered_and_never_published() {
    let r = rig();
    let mut p = Raw::producer(&r.path);
    p.send(REG);
    p.recv();
    for bad in [
        "not json",
        r#"{"type":"data","sensor":"t","values":[1,2]}"#,
        r#"{"type":"data","sensor":"t","values":[null]}"#,
        r#"{"type":"data","sensor":"t","values":["1"]}"#,
        r#"{"type":"data","sensor":"x","values":[1]}"#,
        r#"{"type":"data","sensor":"t","t_ns":18446744073709551615,"values":[1]}"#,
        r#"{"type":"launch"}"#,
        r#"{"type":"register","sensor":"b","kind":"k","name":"","unit":"","channels":["v"],"data_type":"f32"}"#,
        r#"{"type":"register","sensor":"b","kind":"k","name":"n","unit":"","channels":["v"],"data_type":"u8"}"#,
        r#"{"type":"register","sensor":"b","kind":"k","name":"n","unit":"","channels":["v"],"data_type":"f32","simulatd":true}"#,
    ] {
        p.send(bad);
        let a = p.recv();
        assert!(a.starts_with(r#"{"type":"error""#) && a.contains(r#""fatal":false"#), "{bad} -> {a}");
    }
    assert_eq!(r.host.count("ext/raw/t"), 0);
    p.send(&"x".repeat(70_000));
    wait("oversized line ends the connection", || r.host.with("ext/raw/t", |e| e.status.is_some()).unwrap());
}

#[test]
fn greeting_rules() {
    let r = rig();
    for bad in [r#"{"type":"bye"}"#, r#"{"type":"hello","version":2,"name":"a"}"#, r#"{"type":"hello","version":1,"name":"a/b"}"#] {
        assert!(Raw::open(&r.path, bad).recv().contains(r#""fatal":true"#));
    }
    let _first = Raw::producer(&r.path);
    assert!(Raw::open(&r.path, r#"{"type":"hello","version":1,"name":"raw"}"#).recv().contains("already connected"));
    assert!(BridgeServer::start(&r.path, 0o660, r.host.clone()).is_err(), "socket of a live daemon is not stolen");
}

#[test]
fn consumers_get_remote_data_and_slow_ones_are_told_about_losses() {
    let r = rig();
    let s = r.server.as_ref().unwrap();
    let mut c = Raw::open(&r.path, r#"{"type":"hello","version":1,"name":"c","role":"consumer"}"#);
    c.recv();
    let batch = |n: u64| SampleBatch::new(Sample { sequence: n, timestamp_ns: n, accuracy: 3, values: SampleValues::F32(vec![0.5; 32]) }).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    s.deliver(DeviceId([1; 16]), StreamId(4), &batch(9));
    assert!(c.recv().starts_with(r#"{"type":"samples","device":"01010101010101010101010101010101","stream":4,"seq":9,"t_ns":[9],"values":[[0.5"#));
    let t = Instant::now();
    (0..20_000).for_each(|n| s.deliver(DeviceId([1; 16]), StreamId(4), &batch(n)));
    assert!(t.elapsed() < Duration::from_secs(5), "delivery never waits for a consumer");
    let (mut got, mut lost) = (0, 0);
    while got + lost < 20_000 {
        match serde_json::from_str(&c.recv()).unwrap() {
            ServerMessage::Samples { .. } => got += 1,
            ServerMessage::Dropped { batches } => lost += batches,
            m => panic!("{m:?}"),
        }
    }
    assert!(lost > 0);
}

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn client_works(mut start: impl FnMut(&Path) -> Child, key: &str, channels: usize) {
    let mut r = rig();
    let _child = Kill(start(&r.path));
    wait("registration", || r.host.with(key, |e| e.desc.as_ref().unwrap().simulated).unwrap_or(false));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(r.host.count(key), 0, "idle until asked");
    assert_eq!(r.host.set_rate(key, Some(500.0)).unwrap(), 100.0);
    wait("data", || r.host.count(key) > 100);
    let (first, last, n) = r.host.with(key, |e| (e.data[0].0, e.data.last().unwrap().0, e.data.len())).unwrap();
    let hz = (n - 1) as f64 * 1e9 / (last - first) as f64;
    assert!((60.0..110.0).contains(&hz), "{hz} Hz");
    assert_eq!(r.host.with(key, |e| e.data[0].2.len()), Some(channels));
    r.host.set_rate(key, None).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let n = r.host.count(key);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(r.host.count(key), n, "stopped");
    // Daemon restart: the client comes back by itself.
    r.server = None;
    wait("disconnect", || r.host.with(key, |e| e.status.is_some()).unwrap());
    r.host.0.lock().unwrap().clear();
    wait("restart", || {
        r.server = BridgeServer::start(&r.path, 0o660, r.host.clone()).ok();
        r.server.is_some()
    });
    wait("re-registration", || r.host.with(key, |e| e.status.is_none()).unwrap_or(false));
}

#[test]
fn python_client() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/clients/python/example_simulated.py");
    client_works(|p| Command::new("python3").arg("-B").arg(script).arg(p).spawn().unwrap(), "ext/example-py/sine", 1);
}

#[test]
fn cpp_client() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("example");
    let src = concat!(env!("CARGO_MANIFEST_DIR"), "/clients/cpp/example_simulated.cpp");
    let ok = Command::new("g++").args(["-std=c++17", "-O1", "-Wall", "-Wextra", "-Wpedantic", "-Werror", "-pthread", src, "-o"]).arg(&bin).status().unwrap();
    assert!(ok.success());
    client_works(|p| Command::new(&bin).arg(p).spawn().unwrap(), "ext/example-cpp/sine", 2);
}
