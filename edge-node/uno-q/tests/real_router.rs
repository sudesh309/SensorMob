//! The real UNO Q daemon, the real `arduino-router` and the real sketch with
//! Arduino's real library, all on this PC. Pins, Zephyr and the serial driver
//! are replaced and the values are generated; no board is involved.
//!
//! Run with `scripts/build-mcu.sh router`, which builds the two programs.

use sb_phone_sim::{wait, Phone};
use sb_protocol::*;
use std::io::{BufRead, BufReader};
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn program(var: &str) -> Command {
    Command::new(std::env::var_os(var).unwrap_or_else(|| panic!("{var} is not set; use scripts/build-mcu.sh router")))
}
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

struct Board {
    tmp: tempfile::TempDir,
    terminal: String,
    router: Option<Kill>,
    phone: Phone,
    id: DeviceId,
    _daemon: Kill,
    _mcu: Kill,
}

impl Board {
    fn socket(&self) -> PathBuf {
        self.tmp.path().join("router.sock")
    }
    fn start_router(&mut self) {
        self.router = Some(router(&self.socket(), &self.terminal));
    }
    fn active(&self, name: &str) -> bool {
        self.phone.sensor(self.id, name).is_some_and(|s| s.availability == Availability::Active)
    }
    fn mcu_up(&self) -> bool {
        self.phone.node.remote_device(self.id).unwrap().health.is_some_and(|h| h.mcu_link_up == Some(true))
    }
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let mut mcu = Kill(program("SB_BOARD").stdout(Stdio::piped()).spawn().unwrap());
        let mut terminal = String::new();
        BufReader::new(mcu.0.stdout.take().unwrap()).read_line(&mut terminal).unwrap();
        let terminal = terminal.trim().to_owned();
        let sock = tmp.path().join("router.sock");
        let router = router(&sock, &terminal);

        let (d, port) = (tmp.path().display(), free_port());
        let cfg = format!(
            "listen='127.0.0.1:{port}'\ndiscovery=false\nstate_dir='{d}/state'\nruntime_dir='{d}/run'\nrecordings_dir='{d}/rec'\n[sources]\nhwmon=false\niio=false\n[mcu]\nrouter_socket='{}'\n",
            sock.display()
        );
        std::fs::write(tmp.path().join("c.toml"), cfg).unwrap();
        let run = |args: &[&str]| {
            let mut c = Command::new(env!("CARGO_BIN_EXE_sensbridge-unoq"));
            c.arg("--config").arg(tmp.path().join("c.toml")).args(args);
            c
        };
        let daemon = Kill(run(&[]).spawn().unwrap());
        wait("daemon", || run(&["status"]).output().unwrap().status.success());
        let out = String::from_utf8(run(&["pair"]).output().unwrap().stdout).unwrap();
        let code = out.lines().next().unwrap().rsplit_once(' ').unwrap().1.to_owned();
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let phone = Phone::new(&tmp.path().join("phone")).unwrap();
        let id = phone.pair(addr, &code).unwrap();
        phone.connect(id, addr).unwrap();
        wait("the sketch's inputs", || phone.sensor(id, "Analog A0").is_some() && phone.sensor(id, "Digital D3").is_some());
        Self { tmp, terminal, router: Some(router), phone, id, _daemon: daemon, _mcu: mcu }
    }
}

fn router(sock: &std::path::Path, terminal: &str) -> Kill {
    let monitor = format!("127.0.0.1:{}", free_port());
    Kill(program("SB_ROUTER").arg("--unix-port").arg(sock).args(["--serial-port", terminal, "--serial-baudrate", "115200", "--monitor-port", &monitor]).spawn().unwrap())
}

/// Like `wait`, for steps that take as long as the link's timeouts.
fn wait_long(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(40);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "needs Arduino's software; run scripts/build-mcu.sh router"]
fn sketch_and_real_router_understand_each_other() {
    let mut b = Board::new();
    let a0 = b.phone.sensor(b.id, "Analog A0").unwrap();
    assert_eq!((a0.clock, &a0.unit[..]), (ClockDomain::McuUptime, "count"));
    b.phone.subscribe(b.id, a0.sensor_id, 100.0).unwrap();
    wait("readings", || b.phone.count(a0.sensor_id) > 200);
    let s = b.phone.samples(a0.sensor_id);
    assert!(s.windows(2).all(|w| w[1].sequence == w[0].sequence + 1 && w[1].timestamp_ns > w[0].timestamp_ns), "a reading is missing or out of order");
    wait("link", || b.mcu_up());

    // The router restarts and has forgotten who receives what. On this PC the
    // sketch keeps running, as if the board was not reset with it.
    b.router = None;
    wait_long("the loss is noticed", || !b.active("Analog A0"));
    b.start_router();
    wait_long("the link is back", || b.active("Analog A0"));
    let n = b.phone.count(a0.sensor_id);
    wait("readings again", || b.phone.count(a0.sensor_id) > n + 100);
}

/// What the serial line carries. Printed, because it is a property of the line.
#[test]
#[ignore = "needs Arduino's software; run scripts/build-mcu.sh router"]
fn throughput_of_the_serial_line() {
    let b = Board::new();
    let all: Vec<_> = b.phone.info(b.id).unwrap().sensors.into_iter().filter(|s| s.clock == ClockDomain::McuUptime).collect();
    for rate in [25.0, 50.0, 100.0, 200.0] {
        for s in &all {
            b.phone.subscribe(b.id, s.sensor_id, rate).unwrap();
        }
        std::thread::sleep(Duration::from_secs(2));
        let before: Vec<_> = all.iter().map(|s| b.phone.count(s.sensor_id)).collect();
        let t = Instant::now();
        std::thread::sleep(Duration::from_secs(5));
        let got: usize = all.iter().zip(&before).map(|(s, n)| b.phone.count(s.sensor_id) - n).sum();
        let secs = t.elapsed().as_secs_f64();
        let share = got as f64 / secs / (rate * all.len() as f64);
        let warnings = b.phone.node.remote_device(b.id).unwrap().health.map(|h| h.warnings).unwrap_or_default();
        println!("{} inputs at {rate} Hz: {:.0} readings per second, {:.1} % of those asked for; {warnings:?}", all.len(), got as f64 / secs, share * 100.0);
        assert!(b.mcu_up(), "the link must survive a full line");
        if rate <= 100.0 {
            assert!(share > 0.98, "the line carries this");
        } else {
            assert!(share > 0.98 || !warnings.is_empty(), "losses must be reported");
        }
    }
}
