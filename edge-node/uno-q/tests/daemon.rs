//! The real UNO Q daemon with the real firmware protocol code (compiled for
//! the host) behind a MOCK arduino-router. SIMULATED sensors; no board.

use rmpv::Value;
use sb_mcu_sim::SimMcu;
use sb_phone_sim::{wait, Phone};
use sb_protocol::*;
use std::io::Write;
use std::net::{SocketAddr, TcpListener};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_sensbridge-unoq");
struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn send(s: &mut UnixStream, v: Vec<Value>) -> bool {
    let mut b = vec![];
    rmpv::encode::write_value(&mut b, &Value::Array(v)).unwrap();
    s.write_all(&b).is_ok()
}

/// Forwards between one client and the board, like arduino-router does.
struct Router {
    mcu: Arc<Mutex<SimMcu>>,
    stop: Arc<AtomicBool>,
}
impl Router {
    fn start(path: &Path) -> Self {
        let _ = std::fs::remove_file(path);
        let l = UnixListener::bind(path).unwrap();
        l.set_nonblocking(true).unwrap();
        let mcu = Arc::new(Mutex::new(SimMcu::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (m, st) = (mcu.clone(), stop.clone());
        std::thread::spawn(move || {
            let client: Arc<Mutex<Option<UnixStream>>> = Arc::default();
            let mut last = Instant::now();
            while !st.load(Ordering::Relaxed) {
                if let Ok((c, _)) = l.accept() {
                    c.set_nonblocking(false).unwrap();
                    let (m, slot) = (m.clone(), client.clone());
                    std::thread::spawn(move || {
                        let mut w = c.try_clone().unwrap();
                        let mut r = std::io::BufReader::new(c);
                        while let Ok(Value::Array(v)) = rmpv::decode::read_value(&mut r) {
                            match v[0].as_u64().unwrap() {
                                0 => {
                                    assert_eq!((v[2].as_str(), v[3][0].as_str()), (Some("$/register"), Some("sb_up")));
                                    send(&mut w, vec![1.into(), v[1].clone(), Value::Nil, true.into()]);
                                    *slot.lock().unwrap() = Some(w.try_clone().unwrap());
                                }
                                2 => {
                                    assert_eq!(v[1].as_str(), Some("sb_down"));
                                    m.lock().unwrap().receive(v[2][0].as_str().unwrap());
                                }
                                _ => {}
                            }
                        }
                        *slot.lock().unwrap() = None;
                    });
                }
                std::thread::sleep(Duration::from_millis(2));
                let us = last.elapsed().as_micros() as u64;
                last += Duration::from_micros(us);
                let mut b = m.lock().unwrap();
                if b.rate_mhz(1) > 0 {
                    b.publish_volts(1.25);
                }
                b.advance(us);
                while let Some(t) = b.take() {
                    if let Some(c) = client.lock().unwrap().as_mut() {
                        send(c, vec![2.into(), "sb_up".into(), Value::Array(vec![t.into()])]);
                    }
                }
            }
            if let Some(c) = client.lock().unwrap().as_ref() {
                let _ = c.shutdown(std::net::Shutdown::Both);
            };
        });
        Self { mcu, stop }
    }
}

#[test]
fn microcontroller_sensors_reach_the_phone() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path().display();
    let sock = tmp.path().join("router.sock");
    let router = Router::start(&sock);
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let cfg = format!(
        "listen='127.0.0.1:{port}'\ndiscovery=false\nstate_dir='{d}/state'\nruntime_dir='{d}/run'\nrecordings_dir='{d}/rec'\n[sources]\nhwmon=false\niio=false\n[mcu]\nrouter_socket='{}'\n",
        sock.display()
    );
    std::fs::write(tmp.path().join("c.toml"), cfg).unwrap();
    let run = |args: &[&str]| {
        let mut c = Command::new(BIN);
        c.arg("--config").arg(tmp.path().join("c.toml")).args(args);
        c
    };
    let _daemon = Kill(run(&[]).spawn().unwrap());
    wait("daemon", || run(&["status"]).output().unwrap().status.success());
    let out = String::from_utf8(run(&["pair"]).output().unwrap().stdout).unwrap();
    let code = out.lines().next().unwrap().rsplit_once(' ').unwrap().1.to_owned();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let phone = Phone::new(&tmp.path().join("phone")).unwrap();
    let id = phone.pair(addr, &code).unwrap();
    phone.connect(id, addr).unwrap();
    wait("mcu sensors", || phone.sensor(id, "sim adc").is_some() && phone.sensor(id, "sim imu").is_some());
    let adc = phone.sensor(id, "sim adc").unwrap();
    assert!(adc.simulated, "the simulated board says so");
    assert_eq!((adc.clock, adc.rates.max_hz, &adc.kind), (ClockDomain::McuUptime, Some(1000.0), &SensorKind::Voltage));

    let rate = || router.mcu.lock().unwrap().rate_mhz(1);
    assert_eq!(rate(), 0, "idle until subscribed");
    phone.subscribe(id, adc.sensor_id, 5000.0).unwrap();
    wait("rate on the board", || rate() == 1_000_000);
    wait("samples", || phone.count(adc.sensor_id) > 200);
    let s = phone.samples(adc.sensor_id);
    assert!(s.iter().all(|s| s.values == SampleValues::F32(vec![1.25])));
    let now = router.mcu.lock().unwrap().now_us() * 1000;
    assert!(s.iter().all(|s| s.timestamp_ns <= now), "original microcontroller time");
    wait("health", || phone.node.remote_device(id).unwrap().health.is_some_and(|h| h.mcu_link_up == Some(true)));

    // The board resets: its configuration is restored without the phone.
    *router.mcu.lock().unwrap() = SimMcu::new();
    wait("restored rate", || rate() == 1_000_000);

    // The router service restarts.
    let status = || phone.sensor(id, "sim adc").unwrap().availability;
    router.stop.store(true, Ordering::Relaxed);
    wait("unavailable", || status() == Availability::TemporarilyUnavailable);
    assert!(phone.connected(id), "the phone keeps its connection");
    let router = Router::start(&sock);
    wait("back", || status() == Availability::Active && router.mcu.lock().unwrap().rate_mhz(1) == 1_000_000);
    let n = phone.count(adc.sensor_id);
    wait("samples again", || phone.count(adc.sensor_id) > n + 100);
    router.mcu.lock().unwrap().fault(1, 3);
    wait("fault", || status() == Availability::Faulted);
    router.stop.store(true, Ordering::Relaxed);
}
