use crate::message::*;
use sb_protocol::*;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_LINE: u64 = 64 * 1024;
const MAX_CLIENTS: usize = 32;
const MAX_SENSORS_PER_CLIENT: usize = 64;
const CONSUMER_QUEUE: usize = 1024;
/// A producer that keeps sending rubbish is disconnected.
const MAX_ERRORS: u32 = 100;
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

/// Switches a producer's sensor. Must not block.
pub type RateControl = Arc<dyn Fn(Option<f64>) -> Result<f64, String> + Send + Sync>;

/// What the bridge needs from the device it runs in.
pub trait BridgeHost: Send + Sync + 'static {
    type Sensor: Send;
    /// `key` is unique device-wide. Registering a key again replaces it.
    fn register(&self, key: &str, d: SensorDescriptor, control: RateControl) -> Result<(SensorId, Self::Sensor), String>;
    fn publish(&self, s: &Self::Sensor, t_ns: u64, accuracy: i8, v: SampleValues) -> Result<(), String>;
    fn set_status(&self, s: &Self::Sensor, status: Status, message: Option<String>);
    fn remove(&self, s: Self::Sensor);
    fn now_ns(&self) -> u64;
}

struct Consumer {
    tx: SyncSender<Arc<str>>,
    dropped: Arc<AtomicU64>,
}

struct Shared {
    stop: AtomicBool,
    clients: Mutex<HashMap<u64, UnixStream>>,
    consumers: Mutex<Vec<Consumer>>,
    /// Producer names in use; one connection per name.
    names: Mutex<std::collections::HashSet<String>>,
}

pub struct BridgeServer {
    shared: Arc<Shared>,
    path: PathBuf,
}

impl Drop for BridgeServer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        let _ = UnixStream::connect(&self.path); // wake the accept loop
        for c in guard(&self.shared.clients).values() {
            let _ = c.shutdown(std::net::Shutdown::Both);
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

fn guard<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl BridgeServer {
    /// Listen on `path` with the given permission bits.
    pub fn start<H: BridgeHost>(path: &Path, mode: u32, host: Arc<H>) -> io::Result<Self> {
        if UnixStream::connect(path).is_ok() {
            return Err(io::Error::new(io::ErrorKind::AddrInUse, "another process serves this socket"));
        }
        match std::fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let l = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            clients: Mutex::default(),
            consumers: Mutex::default(),
            names: Mutex::default(),
        });
        let s = shared.clone();
        std::thread::Builder::new().name("sensor-bridge".into()).spawn(move || {
            for (id, c) in (0u64..).zip(l.incoming()) {
                if s.stop.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(c) = c else {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                {
                    let mut all = guard(&s.clients);
                    let Ok(handle) = c.try_clone() else { continue };
                    if all.len() >= MAX_CLIENTS {
                        continue;
                    }
                    all.insert(id, handle);
                    // Checked under the lock so shutdown cannot miss this one.
                    if s.stop.load(Ordering::Relaxed) {
                        return;
                    }
                }
                let (s2, h) = (s.clone(), host.clone());
                let r = std::thread::Builder::new().name("bridge-client".into()).spawn(move || {
                    if let Err(e) = Client::serve(c, &s2, &*h) {
                        log::info!("bridge client left: {e}");
                    }
                    guard(&s2.clients).remove(&id);
                });
                if r.is_err() {
                    guard(&s.clients).remove(&id);
                }
            }
        })?;
        Ok(Self { shared, path: path.to_owned() })
    }

    /// Hand samples of a paired device to all consumers. Never blocks.
    pub fn deliver(&self, device: DeviceId, stream: StreamId, b: &SampleBatch) {
        let mut c = guard(&self.shared.consumers);
        if c.is_empty() {
            return;
        }
        let m = ServerMessage::Samples {
            device,
            stream: stream.0,
            seq: b.first().sequence,
            t_ns: b.samples().iter().map(|s| s.timestamp_ns).collect(),
            values: b.samples().iter().map(|s| s.values.to_f64()).collect(),
        };
        let line: Arc<str> = line(&m).into();
        c.retain(|c| match c.tx.try_send(line.clone()) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                c.dropped.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        });
    }
}

fn line(m: &ServerMessage) -> String {
    serde_json::to_string(m).expect("plain data") + "\n"
}

struct Client {
    out: Arc<Mutex<UnixStream>>,
}

impl Client {
    fn send(&self, m: &ServerMessage) -> io::Result<()> {
        guard(&self.out).write_all(line(m).as_bytes())
    }

    fn reject<T>(&self, text: &str) -> io::Result<T> {
        let _ = self.send(&ServerMessage::Error { message: text.into(), fatal: true });
        Err(io::Error::new(io::ErrorKind::InvalidData, text.to_owned()))
    }

    fn serve<H: BridgeHost>(sock: UnixStream, shared: &Arc<Shared>, host: &H) -> io::Result<()> {
        sock.set_write_timeout(Some(WRITE_TIMEOUT))?;
        sock.set_read_timeout(Some(Duration::from_secs(10)))?; // for the hello only
        let me = Self { out: Arc::new(Mutex::new(sock.try_clone()?)) };
        let mut r = BufReader::new(sock);
        let (version, name, role) = match read_line(&mut r)?.map(|l| serde_json::from_str(&l)) {
            Some(Ok(ClientMessage::Hello { version, name, role })) => (version, name, role),
            _ => return me.reject("the first message must be hello"),
        };
        if version != BRIDGE_VERSION {
            return me.reject(&format!("version {version} is not supported, use {BRIDGE_VERSION}"));
        }
        if name.is_empty() || name.len() > 64 || name.contains('/') || name.chars().any(char::is_control) {
            return me.reject("name must be 1 to 64 printable characters without '/'");
        }
        r.get_ref().set_read_timeout(None)?;
        if role == Role::Consumer {
            me.send(&ServerMessage::Welcome { version: BRIDGE_VERSION })?;
            return me.consume(r, shared);
        }
        if !guard(&shared.names).insert(name.clone()) {
            return me.reject("a producer with this name is already connected");
        }
        let mut sensors = HashMap::new();
        let end = me
            .send(&ServerMessage::Welcome { version: BRIDGE_VERSION })
            .and_then(|()| me.produce(&mut r, &name, host, &mut sensors));
        for (_, (_, _, s)) in sensors {
            match &end {
                Ok(()) => host.remove(s),
                // Keep it listed: subscriptions resume when the producer is back.
                Err(_) => host.set_status(&s, Status::Unavailable, Some("producer disconnected".into())),
            }
        }
        guard(&shared.names).remove(&name);
        end
    }

    /// `Ok` only after an orderly goodbye.
    #[allow(clippy::type_complexity)]
    fn produce<H: BridgeHost>(
        &self,
        r: &mut BufReader<UnixStream>,
        name: &str,
        host: &H,
        sensors: &mut HashMap<String, (DataType, usize, H::Sensor)>,
    ) -> io::Result<()> {
        let mut errors = 0;
        loop {
            let Some(l) = read_line(r)? else {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "disconnected without goodbye"));
            };
            let arrival = host.now_ns();
            let result = match serde_json::from_str::<ClientMessage>(&l) {
                Err(e) => Err(format!("invalid message: {e}")),
                Ok(ClientMessage::Bye) => return Ok(()),
                Ok(m) => self.handle(m, name, host, sensors, arrival),
            };
            if let Err(message) = result {
                errors += 1;
                if errors >= MAX_ERRORS {
                    return self.reject("too many errors");
                }
                self.send(&ServerMessage::Error { message, fatal: false })?;
            }
        }
    }

    fn handle<H: BridgeHost>(
        &self,
        m: ClientMessage,
        name: &str,
        host: &H,
        sensors: &mut HashMap<String, (DataType, usize, H::Sensor)>,
        arrival: u64,
    ) -> Result<(), String> {
        let unknown = |s: &str| format!("sensor {s:?} is not registered");
        match m {
            ClientMessage::Register(reg) => {
                if !sensors.contains_key(&reg.sensor) && sensors.len() >= MAX_SENSORS_PER_CLIENT {
                    return Err("too many sensors".into());
                }
                let d = reg.descriptor()?;
                let (ty, n) = (d.data_type, d.channels.len());
                let (out, key, rates) = (self.out.clone(), reg.sensor.clone(), d.rates.clone());
                let control: RateControl = Arc::new(move |rate| {
                    let rate = rate.map(|r| rates.clamp(r));
                    let m = ServerMessage::Configure { sensor: key.clone(), rate_hz: rate };
                    guard(&out).write_all(line(&m).as_bytes()).map_err(|e| format!("producer: {e}"))?;
                    Ok(rate.unwrap_or(0.0))
                });
                let (id, s) = host.register(&format!("ext/{name}/{}", reg.sensor), d, control)?;
                self.send(&ServerMessage::Registered { sensor: reg.sensor.clone(), sensor_id: id.0 })
                    .map_err(|e| e.to_string())?;
                sensors.insert(reg.sensor, (ty, n, s));
            }
            ClientMessage::Data { sensor, t_ns, accuracy, values } => {
                let (ty, n, s) = sensors.get(&sensor).ok_or_else(|| unknown(&sensor))?;
                let v = convert(*ty, *n, &values)?;
                // 1 s of slack covers clock reads on another CPU, not wrong clocks.
                if t_ns.is_some_and(|t| t > arrival + 1_000_000_000) {
                    return Err("t_ns lies in the future; use CLOCK_BOOTTIME".into());
                }
                host.publish(s, t_ns.unwrap_or(arrival), accuracy.unwrap_or(ACCURACY_UNKNOWN), v)?;
            }
            ClientMessage::Health { sensor, status, message } => {
                let (_, _, s) = sensors.get(&sensor).ok_or_else(|| unknown(&sensor))?;
                host.set_status(s, status, message.map(|m| m.chars().take(200).collect()));
            }
            ClientMessage::Unregister { sensor } => {
                host.remove(sensors.remove(&sensor).ok_or_else(|| unknown(&sensor))?.2);
            }
            ClientMessage::Hello { .. } => return Err("already greeted".into()),
            ClientMessage::Bye => unreachable!("handled by the caller"),
        }
        Ok(())
    }

    fn consume(&self, mut r: BufReader<UnixStream>, shared: &Arc<Shared>) -> io::Result<()> {
        let (tx, rx) = sync_channel(CONSUMER_QUEUE);
        let dropped = Arc::new(AtomicU64::new(0));
        guard(&shared.consumers).push(Consumer { tx, dropped: dropped.clone() });
        let gone = Arc::new(AtomicBool::new(false));
        let g = gone.clone();
        // Consumers send nothing but goodbye; this notices when they leave.
        std::thread::Builder::new().name("bridge-consumer".into()).spawn(move || {
            while let Ok(Some(l)) = read_line(&mut r) {
                if matches!(serde_json::from_str(&l), Ok(ClientMessage::Bye)) {
                    break;
                }
            }
            g.store(true, Ordering::Relaxed);
        })?;
        while !gone.load(Ordering::Relaxed) && !shared.stop.load(Ordering::Relaxed) {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(l) => guard(&self.out).write_all(l.as_bytes())?,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let n = dropped.swap(0, Ordering::Relaxed);
            if n > 0 {
                self.send(&ServerMessage::Dropped { batches: n })?;
            }
        }
        let _ = guard(&self.out).shutdown(std::net::Shutdown::Both);
        Ok(())
    }
}

fn read_line(r: &mut BufReader<UnixStream>) -> io::Result<Option<String>> {
    let mut s = String::new();
    let n = r.by_ref().take(MAX_LINE).read_line(&mut s)?;
    if n == 0 {
        return Ok(None);
    }
    if !s.ends_with('\n') {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long or cut off"));
    }
    Ok(Some(s))
}
