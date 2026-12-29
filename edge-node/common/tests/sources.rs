//! Drivers against fake sysfs trees, a mock I2C bus and a pseudo terminal.
//! SIMULATED: no real bus or sensor is involved.

use sb_core::*;
use sb_edge_common::drivers::{hwmon, i2c, iio, uart};
use sb_edge_common::*;
use sb_protocol::*;
use sb_recorder::{DiskProbe, RecorderConfig};
use sb_sensor_bridge::Status;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(15), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Rig {
    node: Arc<Node>,
    hub: Arc<SensorHub>,
    stop: Stop,
    _dir: tempfile::TempDir,
}
impl Drop for Rig {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let hub = SensorHub::new(dir.path(), None).unwrap();
    let cfg = NodeConfig {
        name: "t".into(),
        kind: DeviceKind::Simulator,
        software_version: "t".into(),
        identity: Identity::generate().unwrap(),
        trust: TrustStore::in_memory(),
        recordings_dir: dir.path().join("r"),
        recorder: RecorderConfig { min_free_bytes: 0, ..Default::default() },
        storage: Arc::new(DiskProbe),
        permissions: Default::default(),
        clock: ClockDomain::LinuxBoottime,
        tuning: Tuning::default(),
    };
    let node = Arc::new(Node::new(cfg, hub.clone()).unwrap());
    hub.attach(&node);
    Rig { node, hub, stop: Default::default(), _dir: dir }
}
impl Rig {
    fn sensor(&self) -> SensorDescriptor {
        self.node.device_info().sensors[0].clone()
    }
    /// Values via a recording: the one place where local samples come out.
    fn capture(&self, f: impl FnOnce()) -> Vec<Sample> {
        let name = self.node.start_recording(sb_recorder::Selection::mode(sb_recorder::Mode::Full)).unwrap();
        f();
        self.node.stop_recording().unwrap();
        assert!(self.node.recorder().wait_finalized(Duration::from_secs(10)));
        let mut out = vec![];
        for e in glob(&self.node.recorder().root().join(name), ".sbr") {
            let mut r = sb_recorder::container::ContainerReader::open(std::fs::File::open(e).unwrap()).unwrap();
            while let Some(c) = r.next_chunk().unwrap() {
                out.extend(c.decode_samples().unwrap().into_samples());
            }
        }
        out
    }
}
fn glob(d: &Path, suffix: &str) -> Vec<std::path::PathBuf> {
    let mut v = vec![];
    for e in std::fs::read_dir(d).unwrap().flatten() {
        if e.path().is_dir() {
            v.extend(glob(&e.path(), suffix));
        } else if e.path().to_string_lossy().ends_with(suffix) {
            v.push(e.path());
        }
    }
    v
}

fn tree(root: &Path, files: &[(&str, &str)]) {
    for (p, c) in files {
        let p = root.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, format!("{c}\n")).unwrap();
    }
}

#[test]
fn hwmon_values_are_scaled_to_si_units() {
    let d = tempfile::tempdir().unwrap();
    tree(
        d.path(),
        &[
            ("class/hwmon/hwmon3/name", "ina226"),
            ("class/hwmon/hwmon3/in1_input", "12050"),
            ("class/hwmon/hwmon3/curr1_input", "-250"),
            ("class/hwmon/hwmon3/power1_input", "3012500"),
            ("class/hwmon/hwmon3/in1_label", "Battery"),
            ("class/hwmon/hwmon3/fan_div_input", "1"),
            ("class/hwmon/hwmon4/name", "cpu_thermal"),
            ("class/hwmon/hwmon4/temp1_input", "48312"),
            ("class/thermal/thermal_zone0/type", "cpu-thermal"),
            ("class/thermal/thermal_zone0/temp", "48312"),
            ("class/thermal/thermal_zone1/type", "gpu-thermal"),
            ("class/thermal/thermal_zone1/temp", "50000"),
            ("class/thermal/cooling_device0/type", "fan"),
        ],
    );
    let got: Vec<_> = hwmon::discover(d.path())
        .into_iter()
        .map(|(_, d, mut s)| {
            assert!(!d.simulated && d.range_min.is_none() && d.validate().is_ok());
            (d.name, d.unit, s.read().unwrap())
        })
        .collect();
    let v = |n: &str, u: &str, x: f64| (n.to_owned(), u.to_owned(), SampleValues::F64(vec![x]));
    let want = [
        v("ina226 curr1", "A", -0.25),
        v("ina226 Battery", "V", 12.05),
        v("ina226 power1", "W", 3.0125),
        v("cpu_thermal temp1", "degC", 48.312),
        v("gpu-thermal", "degC", 50.0),
    ];
    assert_eq!(got.len(), want.len(), "zone 0 must not appear twice: {got:?}");
    for (g, w) in got.iter().zip(&want) {
        assert_eq!((&g.0, &g.1), (&w.0, &w.1));
        assert!((g.2.to_f64()[0] - w.2.to_f64()[0]).abs() < 1e-9);
    }
}

#[test]
fn iio_axes_scale_and_offset() {
    let d = tempfile::tempdir().unwrap();
    let p = "bus/iio/devices/iio:device0/";
    let f = |n: &str| format!("{p}{n}");
    let files: Vec<(String, &str)> = vec![
        (f("name"), "bmi160"),
        (f("in_accel_x_raw"), "100"),
        (f("in_accel_y_raw"), "-100"),
        (f("in_accel_z_raw"), "16384"),
        (f("in_accel_scale"), "0.000598"),
        (f("in_temp_raw"), "10"),
        (f("in_temp_offset"), "20"),
        (f("in_temp_scale"), "1000"),
        (f("in_voltage0_raw"), "2048"),
        (f("in_voltage_scale"), "0.5"),
        (f("in_voltage1_raw"), "7"),
        (f("in_voltage1_scale"), "2"),
        (f("in_pressure_input"), "101.325"),
        (f("in_pressure_raw"), "1"),
        (f("in_illuminance_raw"), "33"),
        (f("in_activity_still_input"), "1"),
    ];
    let files: Vec<_> = files.iter().map(|(a, b)| (a.as_str(), *b)).collect();
    tree(d.path(), &files);
    let mut got = std::collections::BTreeMap::new();
    for (_, d, mut s) in iio::discover(d.path()) {
        got.insert(d.name.clone(), (d.unit.clone(), d.channels.clone(), s.read().unwrap().to_f64()));
    }
    let check = |n: &str, unit: &str, v: &[f64]| {
        let g = &got[n];
        assert_eq!(g.0, unit);
        assert!(g.2.len() == v.len() && g.2.iter().zip(v).all(|(a, b)| (a - b).abs() < 1e-9), "{n}: {g:?}");
    };
    assert_eq!(got["bmi160 accel"].1, ["x", "y", "z"]);
    check("bmi160 accel", "m/s^2", &[0.0598, -0.0598, 16384.0 * 0.000598]);
    check("bmi160 temp", "degC", &[30.0]);
    check("bmi160 voltage0", "V", &[1.024]);
    check("bmi160 voltage1", "V", &[0.014]);
    check("bmi160 pressure", "hPa", &[1013.25]);
    check("bmi160 illuminance", "count", &[33.0]);
    assert_eq!(got.len(), 6);
}

type Log = Arc<Mutex<Vec<String>>>;
struct MockBus(Log, Arc<AtomicBool>);
impl i2c::Bus for MockBus {
    fn write(&mut self, a: u16, d: &[u8]) -> io::Result<()> {
        self.0.lock().unwrap().push(format!("{a:02x} W{d:02x?}"));
        Ok(())
    }
    fn write_read(&mut self, a: u16, o: &[u8], i: &mut [u8]) -> io::Result<()> {
        if self.1.load(Ordering::Relaxed) {
            return Err(io::Error::other("no acknowledge"));
        }
        self.0.lock().unwrap().push(format!("{a:02x} R{o:02x?}"));
        i.copy_from_slice(&[0x40, 0x00, 0xc0, 0x00]);
        Ok(())
    }
}

const I2C: &str = "name='imu'\nkind='accelerometer'\nunit='m/s^2'\nbus='/dev/i2c-1'\naddress=0x68\ninit=[[0x6b,0]]\nshutdown=[[0x6b,0x40]]\nregister=[0x3b]\nlength=4\nmax_rate_hz=200
fields=[{channel='x',signed=true,scale=0.5},{channel='y',byte=2,signed=true}]";

#[test]
fn i2c_sensor_powers_up_faults_recovers_and_powers_down() {
    let r = rig();
    let (log, broken) = (Log::default(), Arc::new(AtomicBool::new(false)));
    let (l, b) = (log.clone(), broken.clone());
    let (k, d, s) = i2c::I2cSensor::with_bus(toml::from_str(I2C).unwrap(), Box::new(move || Ok(Box::new(MockBus(l.clone(), b.clone()))))).unwrap();
    spawn_polled(&r.hub, &k, d, Box::new(s), &r.stop).unwrap();
    let id = r.sensor().sensor_id;
    std::thread::sleep(Duration::from_millis(50));
    assert!(log.lock().unwrap().is_empty(), "bus untouched without demand");
    assert_eq!(r.node.enable_sensor(id, Some(1000.0)).unwrap(), Some(200.0));
    let got = r.capture(|| std::thread::sleep(Duration::from_millis(500)));
    assert!((60..=110).contains(&got.len()), "{} samples in 0.5 s at 200 Hz", got.len());
    assert!(got.iter().all(|s| s.values == SampleValues::F64(vec![8192.0, -16384.0])));
    assert!(got.windows(2).all(|w| w[1].timestamp_ns > w[0].timestamp_ns && w[1].sequence == w[0].sequence + 1));
    assert_eq!(log.lock().unwrap()[..2], ["68 W[6b, 00]", "68 R[3b]"]);
    broken.store(true, Ordering::Relaxed);
    wait("fault", || r.sensor().availability == Availability::Faulted);
    assert_eq!(r.sensor().error.as_deref(), Some("no acknowledge"));
    assert!(log.lock().unwrap().last().unwrap() == "68 W[6b, 40]" || log.lock().unwrap().iter().any(|l| l == "68 W[6b, 40]"));
    broken.store(false, Ordering::Relaxed);
    wait("recovery", || r.sensor().availability == Availability::Active);
    assert_eq!(r.sensor().error, None);
    r.node.enable_sensor(id, None).unwrap();
    wait("power down", || log.lock().unwrap().last().unwrap() == "68 W[6b, 40]");
    assert_eq!(r.sensor().availability, Availability::Inactive);
}

#[test]
fn unsafe_i2c_settings_are_refused() {
    let bad = |a: &str, b: &str| i2c::I2cSensor::new(toml::from_str(&I2C.replace(a, b)).unwrap()).is_err();
    assert!(bad("0x68", "0x03"));
    assert!(bad("0x68", "0x78"));
    assert!(bad("length=4", "length=3"));
    assert!(bad("register=[0x3b]", "register=[]"));
    assert!(!bad("", ""));
}

#[test]
fn a_missing_device_is_a_fault_not_a_crash() {
    let r = rig();
    let (k, d, s) = i2c::I2cSensor::new(toml::from_str(&I2C.replace("/dev/i2c-1", "/dev/i2c-does-not-exist")).unwrap()).unwrap();
    spawn_polled(&r.hub, &k, d, Box::new(s), &r.stop).unwrap();
    r.node.enable_sensor(r.sensor().sensor_id, Some(200.0)).unwrap();
    wait("fault", || r.sensor().availability == Availability::Faulted);
}

#[test]
fn uart_lines_become_samples() {
    use rustix::pty::*;
    let r = rig();
    let m = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&m).unwrap();
    unlockpt(&m).unwrap();
    let path = ptsname(&m, vec![]).unwrap().into_string().unwrap();
    let mut m = std::fs::File::from(m);
    let c = format!("name='gps'\nkind='current'\nunit='A'\ndevice='{path}'\nbaud=115200\nchannels=['a','b']");
    uart::spawn(&r.hub, toml::from_str(&c).unwrap(), &r.stop).unwrap();
    let id = r.sensor().sensor_id;
    assert_eq!(r.node.enable_sensor(id, Some(1.0)).unwrap(), None, "no rate is claimed");
    // Opening flushes nothing we rely on: the first partial line is discarded.
    std::thread::sleep(Duration::from_millis(400));
    let got = r.capture(|| {
        m.write_all(b"9,9 cut off\n1,2\r\nrubbish\n3,").unwrap();
        std::thread::sleep(Duration::from_millis(50));
        m.write_all(b"4.5\n").unwrap();
        std::thread::sleep(Duration::from_millis(300));
    });
    assert_eq!(got.iter().map(|s| s.values.to_f64()).collect::<Vec<_>>(), [[1.0, 2.0], [3.0, 4.5]]);
    drop(m);
    wait("unplugged", || r.sensor().availability == Availability::Faulted);
}

#[test]
fn ids_and_demand_survive_re_registration() {
    let r = rig();
    let (_, d, _) = i2c::I2cSensor::new(toml::from_str(I2C).unwrap()).unwrap();
    let calls = Arc::new(Mutex::new(vec![]));
    let reg = |key: &str, tag: u32| {
        let c = calls.clone();
        r.hub.register(key, d.clone(), Arc::new(move |x| {
            c.lock().unwrap().push((tag, x));
            Ok(x.unwrap_or(0.0))
        })).unwrap()
    };
    let old = reg("a", 1);
    r.node.enable_sensor(old.id(), Some(5.0)).unwrap();
    let new = reg("a", 2);
    assert_eq!(old.id(), new.id());
    assert_ne!(reg("b", 3).id(), new.id());
    assert_eq!(*calls.lock().unwrap(), [(1, Some(5.0)), (2, Some(5.0))]);
    old.set_status(Status::Faulted, None);
    assert_eq!(r.sensor().availability, Availability::Active, "a replaced handle has no effect");
    old.remove();
    assert_eq!(r.node.device_info().sensors.len(), 2);
    new.remove();
    assert_eq!(r.node.device_info().sensors.len(), 1);
}
