//! Command line and life cycle common to all daemons.

use crate::admin::{self, Request};
use crate::config::{Config, WhenFull};
use crate::drivers::{gpio, hwmon, i2c::I2cSensor, iio, sim, spi::SpiSensor, uart};
use crate::hub::HubHost;
use crate::{bluetooth, host, spawn_polled, PolledSensor, SensorHub, Stop};
use sb_core::*;
use sb_protocol::*;
use sb_recorder::{DiskProbe, RecorderConfig, StoragePolicy};
use sb_sensor_bridge::BridgeServer;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Adds board-specific facts to each health report.
pub type HealthProbe = Box<dyn Fn(&mut HealthReport) + Send>;

/// Starts board-specific parts; may add to the health report.
pub type ExtraFn = fn(&Config, &Arc<Node>, &Arc<SensorHub>, &Stop) -> Result<Option<HealthProbe>, String>;

/// What distinguishes one daemon from another.
pub struct Profile {
    pub binary: &'static str,
    pub kind: DeviceKind,
    pub default_config: &'static str,
    /// Start board-specific sources.
    pub extra: ExtraFn,
}

const USAGE: &str = "\
commands:
  run                          run the daemon (default)
  check                        validate the configuration file
  status | sensors | sessions
  pair [SECONDS]               allow one phone to pair and show the code
  unpair DEVICE_ID
  push DEVICE_ID SENSOR HZ     send a sensor to a device (HZ 0 stops)
  enable SENSOR HZ             run a sensor for local use (HZ 0 stops)
  record start [MODE] | stop   MODE: full, uplink, downlink, bidirectional,
                               sensor_only, camera_only
  verify SESSION
options:
  --config FILE";

/// Entry point of a daemon binary.
pub fn main(p: Profile) -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut path = PathBuf::from(p.default_config);
    if let Some(i) = args.iter().position(|a| a == "--config") {
        if i + 1 >= args.len() {
            eprintln!("--config needs a file name");
            return ExitCode::from(2);
        }
        path = args.remove(i + 1).into();
        args.remove(i);
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if matches!(words[..], ["help" | "--help" | "-h"]) {
        println!("usage: {} [--config FILE] COMMAND\n{USAGE}", p.binary);
        return ExitCode::SUCCESS;
    }
    let result = Config::load(&path).and_then(|c| match words[..] {
        [] | ["run"] => run(&p, c),
        ["check"] => sources(&c).map(|_| println!("{} is valid", path.display())),
        _ => {
            let r = parse(&words).ok_or_else(|| format!("unknown command\n{USAGE}"))?;
            print_reply(&r, admin::call(&c.runtime_dir.join("admin.sock"), &r)?);
            Ok(())
        }
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}: {e}", p.binary);
            ExitCode::FAILURE
        }
    }
}

fn parse(w: &[&str]) -> Option<Request> {
    let rate = |s: &str| s.parse::<f64>().ok().filter(|r| r.is_finite() && *r >= 0.0).map(|r| (r > 0.0).then_some(r));
    Some(match w {
        ["status"] => Request::Status,
        ["sensors"] => Request::Sensors,
        ["sessions"] => Request::Sessions,
        ["pair"] => Request::Pair { seconds: 300 },
        ["pair", s] => Request::Pair { seconds: s.parse().ok()? },
        ["unpair", d] => Request::Unpair { device: d.parse().ok()? },
        ["push", d, s, hz] => Request::Push { device: d.parse().ok()?, sensor: s.parse().ok()?, rate_hz: rate(hz)? },
        ["enable", s, hz] => Request::Enable { sensor: s.parse().ok()?, rate_hz: rate(hz)? },
        ["record", "start"] => Request::RecordStart { mode: sb_recorder::Mode::Full },
        ["record", "start", m] => Request::RecordStart { mode: serde_json::from_value((*m).into()).ok().filter(|m| *m != sb_recorder::Mode::Selected)? },
        ["record", "stop"] => Request::RecordStop,
        ["verify", s] => Request::Verify { session: s.to_string() },
        _ => return None,
    })
}

fn print_reply(r: &Request, v: serde_json::Value) {
    match (r, v["code"].as_str()) {
        (Request::Pair { .. }, Some(code)) => {
            println!("Pairing code: {code}");
            println!("Enter it on the phone within {} seconds. It works once.", v["seconds"]);
        }
        _ => println!("{}", serde_json::to_string_pretty(&v).expect("plain data")),
    }
}

/// Logs to stderr; journald adds time and unit. Level from `SENSBRIDGE_LOG`.
struct Logger;
impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= log::max_level() && (m.target().starts_with("sb_") || m.target().starts_with("sensbridge") || m.level() <= log::Level::Warn)
    }
    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            use std::io::Write;
            // sd-daemon(3) priority prefixes; a closed stderr is not an error.
            let p = [3, 4, 6, 7, 7][r.level() as usize - 1];
            let line = format!("<{p}>{}: {}\n", r.target(), r.args());
            let _ = std::io::stderr().write_all(line.as_bytes()); // one write per line
        }
    }
    fn flush(&self) {}
}

type Polled = Vec<(String, SensorDescriptor, Box<dyn PolledSensor>)>;

fn boxed<S: PolledSensor + 'static>(v: Vec<(String, SensorDescriptor, S)>) -> impl Iterator<Item = (String, SensorDescriptor, Box<dyn PolledSensor>)> {
    v.into_iter().map(|(k, d, s)| (k, d, Box::new(s) as _))
}

fn sources(c: &Config) -> Result<Polled, String> {
    let sys = Path::new("/sys");
    let mut v: Polled = vec![];
    if c.sources.hwmon {
        v.extend(boxed(hwmon::discover(sys)));
    }
    if c.sources.iio {
        v.extend(boxed(iio::discover(sys)));
    }
    v.extend(boxed(c.i2c.iter().cloned().map(I2cSensor::new).collect::<Result<_, _>>()?));
    v.extend(boxed(c.spi.iter().cloned().map(SpiSensor::new).collect::<Result<_, _>>()?));
    if c.sources.simulated {
        v.extend(boxed(sim::sensors()));
    }
    let mut seen = std::collections::HashSet::new();
    match v.iter().find(|s| !seen.insert(&s.0)) {
        Some(s) => Err(format!("two sensors are both called {}", s.0)),
        None => Ok(v),
    }
}

fn make_dir(p: &Path, mode: u32) -> Result<(), String> {
    std::fs::DirBuilder::new().recursive(true).mode(mode).create(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// sd_notify(3) without libsystemd. A no-op outside systemd.
fn notify(state: &str) {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixDatagram};
    let Some(p) = std::env::var_os("NOTIFY_SOCKET") else { return };
    let addr = match p.to_str().and_then(|s| s.strip_prefix('@')) {
        Some(name) => SocketAddr::from_abstract_name(name),
        None => SocketAddr::from_pathname(&p),
    };
    let sent = addr.and_then(|a| UnixDatagram::unbound()?.send_to_addr(state.as_bytes(), &a));
    if let Err(e) = sent {
        log::debug!("systemd notification: {e}");
    }
}

fn run(p: &Profile, c: Config) -> Result<(), String> {
    let level = std::env::var("SENSBRIDGE_LOG").ok().and_then(|l| l.parse().ok()).unwrap_or(log::LevelFilter::Info);
    if log::set_logger(&Logger).is_ok() {
        log::set_max_level(level);
    }
    let polled = sources(&c)?;
    let stop: Stop = Default::default();
    for s in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        // A second signal terminates at once.
        signal_hook::flag::register_conditional_shutdown(s, 1, stop.clone()).map_err(|e| e.to_string())?;
        signal_hook::flag::register(s, stop.clone()).map_err(|e| e.to_string())?;
    }
    make_dir(&c.state_dir, 0o700)?;
    make_dir(&c.runtime_dir, 0o750)?;
    make_dir(&c.recordings_dir, 0o750)?;
    let text = |e: CoreError| e.to_string();

    let hub = SensorHub::new(&c.state_dir, Some(c.runtime_dir.clone())).map_err(|e| e.to_string())?;
    let min_free = c.recording.keep_free_mb << 20;
    let hostname = || std::fs::read_to_string("/proc/sys/kernel/hostname").map(|s| s.trim().to_owned()).ok().filter(|s| !s.is_empty());
    let node = Node::new(
        NodeConfig {
            name: c.name.clone().or_else(hostname).unwrap_or_else(|| p.binary.to_owned()),
            kind: p.kind,
            software_version: env!("CARGO_PKG_VERSION").into(),
            identity: Identity::load_or_create(&c.state_dir.join("identity.bin")).map_err(|e| e.to_string())?,
            trust: TrustStore::open(&c.state_dir.join("trust.json")).map_err(|e| e.to_string())?,
            recordings_dir: c.recordings_dir.clone(),
            recorder: RecorderConfig {
                queue_bytes: c.recording.queue_mb.clamp(1, 1024) << 20,
                min_free_bytes: min_free,
                storage_policy: match c.recording.when_full {
                    WhenFull::Stop => StoragePolicy::Stop,
                    WhenFull::DropVideo => StoragePolicy::DropVideoFirst,
                },
                ..Default::default()
            },
            storage: Arc::new(DiskProbe),
            permissions: PeerPermissions {
                subscribe: c.permissions.read_sensors,
                configure_sensors: c.permissions.configure_sensors,
                control_recording: c.permissions.control_recording,
            },
            clock: ClockDomain::LinuxBoottime,
            tuning: Tuning::default(),
        },
        hub.clone(),
    )
    .map_err(text)?;
    let node = Arc::new(node);
    hub.attach(&node);
    match sb_recorder::recover_sessions(&c.recordings_dir, None) {
        Ok(v) if v.is_empty() => {}
        Ok(v) => log::warn!("recovered interrupted recordings: {}", v.join(", ")),
        Err(e) => log::error!("recordings could not be checked: {e}"),
    }

    let n = polled.len();
    for (key, d, s) in polled {
        spawn_polled(&hub, &key, d, s, &stop).map_err(|e| format!("{key}: {e}"))?;
    }
    c.gpio.iter().try_for_each(|g| gpio::spawn(&hub, g.clone(), &stop))?;
    c.uart.iter().try_for_each(|u| uart::spawn(&hub, u.clone(), &stop))?;
    let probe = (p.extra)(&c, &node, &hub, &stop)?;
    if c.sources.bridge {
        let s = BridgeServer::start(&c.runtime_dir.join("producers.sock"), 0o660, Arc::new(HubHost(hub.clone()))).map_err(|e| format!("sensor bridge: {e}"))?;
        hub.set_bridge(Some(s));
    }
    admin::serve(&c.runtime_dir.join("admin.sock"), node.clone(), stop.clone()).map_err(|e| format!("admin socket: {e}"))?;
    let addr = node.listen(c.listen).map_err(|e| format!("{}: {e}", c.listen))?;
    if c.discovery {
        let mut a = c.listen;
        a.set_port(sb_transport::discovery::DISCOVERY_PORT);
        if let Err(e) = node.serve_discovery(a) {
            log::warn!("discovery is off: {e}"); // e.g. a second daemon on this host
        }
    }
    bluetooth::start(c.bluetooth.clone(), node.clone(), stop.clone(), None).map_err(|e| e.to_string())?;
    log::info!("{} {} listens on {addr}; {n} built-in sensors", p.binary, env!("CARGO_PKG_VERSION"));
    notify("READY=1");

    let mut last: Option<Instant> = None;
    while !stop.load(Ordering::Relaxed) {
        if last.is_none_or(|t| t.elapsed() >= Duration::from_secs(5)) {
            last = Some(Instant::now());
            let mut h = host::health(&c.recordings_dir, min_free);
            if let Some(f) = &probe {
                f(&mut h);
            }
            node.publish_health(h);
            notify("WATCHDOG=1");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    log::info!("stopping");
    notify("STOPPING=1");
    hub.set_bridge(None);
    node.shutdown();
    let _ = std::fs::remove_file(c.runtime_dir.join("admin.sock"));
    log::info!("stopped");
    Ok(())
}
