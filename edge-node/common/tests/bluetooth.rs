//! Bluetooth service against a MOCK BlueZ on a private D-Bus. SIMULATED: the
//! D-Bus contract and the data path are exercised, but no radio, and the real
//! BlueZ daemon may behave differently in details. See tests/hardware.

use rustix::net::*;
use sb_core::*;
use sb_edge_common::bluetooth::*;
use sb_edge_common::config::Bluetooth;
use sb_edge_common::Stop;
use sb_protocol::*;
use sb_recorder::{DiskProbe, RecorderConfig};
use sb_transport::{Link, LinkProvider, PacketIo, PacketLink};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader};
use std::os::fd::OwnedFd;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::blocking::{connection, Connection, Proxy};
use zbus::zvariant::{self, ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{fdo, interface, message::Header};

fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(15), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct Bus(Child, String);
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn private_bus() -> Bus {
    let mut c = Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address"]).stdout(Stdio::piped()).spawn().unwrap();
    let mut l = String::new();
    BufReader::new(c.stdout.take().unwrap()).read_line(&mut l).unwrap();
    Bus(c, l.trim().into())
}

#[derive(Default)]
struct Seen {
    profile: Option<(String, String, bool)>,
    app: Option<String>,
    advert: Option<String>,
}
#[derive(Clone, Default)]
struct Mock(Arc<Mutex<Seen>>);

type Dict = HashMap<String, OwnedValue>;
#[interface(name = "org.bluez.ProfileManager1")]
impl Mock {
    fn register_profile(&self, #[zbus(header)] h: Header<'_>, _p: OwnedObjectPath, uuid: String, options: Dict) {
        let auth = bool::try_from(&*options["RequireAuthentication"]).unwrap();
        self.0.lock().unwrap().profile = Some((h.sender().unwrap().to_string(), uuid, auth));
    }
}
struct Gatt(Mock);
#[interface(name = "org.bluez.GattManager1")]
impl Gatt {
    fn register_application(&self, #[zbus(header)] h: Header<'_>, _p: OwnedObjectPath, _o: Dict) {
        self.0 .0.lock().unwrap().app = Some(h.sender().unwrap().to_string());
    }
}
struct Adv(Mock);
#[interface(name = "org.bluez.LEAdvertisingManager1")]
impl Adv {
    fn register_advertisement(&self, #[zbus(header)] h: Header<'_>, _p: OwnedObjectPath, _o: Dict) {
        self.0 .0.lock().unwrap().advert = Some(h.sender().unwrap().to_string());
    }
}

fn mock_bluez(addr: &str) -> (Connection, Mock) {
    let m = Mock::default();
    let c = connection::Builder::address(addr).unwrap()
        .serve_at("/", fdo::ObjectManager).unwrap()
        .serve_at("/org/bluez", m.clone()).unwrap()
        .serve_at("/org/bluez/hci0", Gatt(m.clone())).unwrap()
        .serve_at("/org/bluez/hci0", Adv(m.clone())).unwrap()
        .name("org.bluez").unwrap()
        .build().unwrap();
    (c, m)
}

struct Quiet;
impl NodeHandler for Quiet {
    fn set_sensor_demand(&self, _: SensorId, r: Option<f64>) -> Result<f64, String> {
        Ok(r.unwrap_or(0.0))
    }
}
#[derive(Default)]
struct Collect(Mutex<Vec<Sample>>);
impl NodeHandler for Collect {
    fn on_samples(&self, _: DeviceId, _: StreamId, b: &SampleBatch) {
        self.0.lock().unwrap().extend_from_slice(b.samples());
    }
}
fn node(h: Arc<dyn NodeHandler>, dir: &std::path::Path, kind: DeviceKind) -> Arc<Node> {
    Arc::new(Node::new(
        NodeConfig {
            name: "t".into(),
            kind,
            software_version: "t".into(),
            identity: Identity::generate().unwrap(),
            trust: TrustStore::in_memory(),
            recordings_dir: dir.join(format!("{kind:?}")),
            recorder: RecorderConfig { min_free_bytes: 0, ..Default::default() },
            storage: Arc::new(DiskProbe),
            permissions: PeerPermissions { subscribe: true, ..Default::default() },
            clock: ClockDomain::LinuxBoottime,
            tuning: Tuning { reconnect_min: Duration::from_millis(50), handshake_burst: 100, ..Default::default() },
        },
        h,
    ).unwrap())
}

const PHONE: &str = "/org/bluez/hci0/dev_00_11_22_33_44_55";

/// Plays BlueZ when a phone opens the RFCOMM channel.
struct Rfcomm(Connection, String);
impl LinkProvider for Rfcomm {
    fn kind(&self) -> TransportKind {
        TransportKind::BluetoothClassic
    }
    fn connect(&self) -> io::Result<Link> {
        let (a, b) = socketpair(AddressFamily::UNIX, SocketType::STREAM, SocketFlags::NONBLOCK, None)?;
        let none: HashMap<&str, Value<'_>> = HashMap::new();
        Proxy::new(&self.0, self.1.as_str(), "/org/sensbridge/rfcomm", "org.bluez.Profile1")
            .and_then(|p| p.call::<_, _, ()>("NewConnection", &(ObjectPath::try_from(PHONE)?, zvariant::Fd::from(&b), none)))
            .map_err(io::Error::other)?;
        let s = std::os::unix::net::UnixStream::from(a);
        s.set_nonblocking(false)?;
        let c = s.try_clone()?;
        Ok(Link {
            kind: self.kind(),
            peer: "mock".into(),
            peer_addr: None,
            reader: Box::new(s.try_clone()?),
            writer: Box::new(s),
            closer: Arc::new(move || _ = c.shutdown(std::net::Shutdown::Both)),
        })
    }
}

/// Plays BlueZ and the air between two GATT peers.
struct Gattc(Connection, String, u16);
struct Packets(OwnedFd, OwnedFd, usize);
impl PacketIo for Packets {
    fn max_packet(&self) -> usize {
        self.2
    }
    fn send(&self, p: &[u8]) -> io::Result<()> {
        assert!(p.len() <= self.2);
        loop {
            match rustix::net::send(&self.0, p, SendFlags::NOSIGNAL) {
                Err(rustix::io::Errno::AGAIN) => std::thread::sleep(Duration::from_millis(1)),
                r => return r.map(|_| ()).map_err(Into::into),
            }
        }
    }
    fn recv(&self) -> io::Result<Vec<u8>> {
        let mut b = vec![0; 600];
        loop {
            match rustix::io::read(&self.1, &mut b) {
                Err(rustix::io::Errno::AGAIN) => std::thread::sleep(Duration::from_millis(1)),
                r => {
                    b.truncate(r?);
                    assert!(b.len() <= self.2, "notification exceeds the MTU");
                    return Ok(b);
                }
            }
        }
    }
    fn close(&self) {
        let _ = (shutdown(&self.0, Shutdown::Both), shutdown(&self.1, Shutdown::Both));
    }
}
impl LinkProvider for Gattc {
    fn kind(&self) -> TransportKind {
        TransportKind::BluetoothLe
    }
    fn connect(&self) -> io::Result<Link> {
        let get = |path: &str, method: &str| -> zbus::Result<(OwnedFd, u16)> {
            let o: HashMap<&str, Value<'_>> = HashMap::from([("device", ObjectPath::try_from(PHONE)?.into()), ("mtu", self.2.into())]);
            let (fd, mtu): (zvariant::OwnedFd, u16) = Proxy::new(&self.0, self.1.as_str(), path, "org.bluez.GattCharacteristic1")?.call(method, &(o,))?;
            Ok((fd.into(), mtu))
        };
        let tx = get("/org/sensbridge/gatt/service0/tx", "AcquireNotify").map_err(io::Error::other)?;
        let rx = get("/org/sensbridge/gatt/service0/rx", "AcquireWrite").map_err(io::Error::other)?;
        assert_eq!((tx.1, rx.1), (self.2, self.2));
        PacketLink::into_link(Arc::new(Packets(rx.0, tx.0, self.2 as usize - 3)), self.kind(), "mock".into())
    }
}

struct Stderr;
impl log::Log for Stderr {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, r: &log::Record<'_>) {
        if r.target().starts_with("sb_") {
            eprintln!("{}: {}", r.target(), r.args());
        }
    }
    fn flush(&self) {}
}

#[test]
fn phone_pairs_and_receives_data_over_both_bluetooth_services() {
    log::set_logger(&Stderr).unwrap();
    log::set_max_level(log::LevelFilter::Debug);
    let bus = private_bus();
    let (bluez, seen) = mock_bluez(&bus.1);
    let dir = tempfile::tempdir().unwrap();
    let pi = node(Arc::new(Quiet), dir.path(), DeviceKind::RaspberryPi);
    let stop: Stop = Default::default();
    start(Bluetooth { classic: true, low_energy: true, ..Default::default() }, pi.clone(), stop.clone(), Some(bus.1.clone())).unwrap();
    wait("registration", || seen.0.lock().unwrap().advert.is_some());
    let (peer, uuid, auth) = seen.0.lock().unwrap().profile.clone().unwrap();
    assert_eq!((uuid.as_str(), auth), (RFCOMM_UUID, false));

    // What BlueZ reads before accepting the application.
    let objects = fdo_objects(&bluez, &peer);
    let ch = |p: &str| objects[&OwnedObjectPath::try_from(p).unwrap()].get("org.bluez.GattCharacteristic1").unwrap().clone();
    let (rx, tx) = (ch("/org/sensbridge/gatt/service0/rx"), ch("/org/sensbridge/gatt/service0/tx"));
    assert_eq!(<&str>::try_from(&*rx["UUID"]).unwrap(), GATT_RX_UUID);
    assert_eq!(<&str>::try_from(&*tx["UUID"]).unwrap(), GATT_TX_UUID);
    assert!(rx.contains_key("WriteAcquired") && tx.contains_key("NotifyAcquired"));

    pi.upsert_sensor(sensor()).unwrap();
    let via: [Arc<dyn LinkProvider>; 3] = [
        Arc::new(Rfcomm(bluez.clone(), peer.clone())),
        Arc::new(Gattc(bluez.clone(), peer.clone(), 247)),
        Arc::new(Gattc(bluez.clone(), peer.clone(), 23)),
    ];
    for v in via {
        eprintln!("--- {:?}", v.kind());
        let got = Arc::new(Collect::default());
        let phone = node(got.clone(), dir.path(), DeviceKind::Android);
        let code = PairingCode::parse(&pi.open_pairing(Duration::from_secs(60)).unwrap().display()).unwrap();
        // The previous LE phone may still be leaving.
        let link = { let mut l = None; wait("link", || { l = v.connect().ok(); l.is_some() }); l.unwrap() };
        assert_eq!(phone.pair(link, code).unwrap(), pi.device_id());
        phone.connect(pi.device_id(), vec![v.clone()]).unwrap();
        wait("connected", || phone.peers()[0].state == ConnectionState::Connected);
        assert_eq!(phone.peers()[0].transport, Some(v.kind()));
        phone.subscribe(pi.device_id(), StreamSpec::Sensor { sensor_id: SensorId(1), rate_hz: 50.0 }).unwrap();
        wait("subscribed", || pi.peers().iter().any(|p| p.device == phone.device_id() && !p.outgoing.is_empty()));
        (0..200).for_each(|n| pi.publish(SensorId(1), n, 3, SampleValues::F64(vec![n as f64])).unwrap());
        wait("samples", || got.0.lock().unwrap().len() == 200);
        assert!(got.0.lock().unwrap().iter().enumerate().all(|(i, s)| s.timestamp_ns == i as u64));
        phone.shutdown();
    }

    // BlueZ restarts: everything is registered again.
    bluez.close().unwrap();
    let (_bluez, seen) = mock_bluez(&bus.1);
    wait("re-registration", || seen.0.lock().unwrap().advert.is_some() && seen.0.lock().unwrap().profile.is_some());
    stop.store(true, Ordering::Relaxed);
}

type Objects = HashMap<OwnedObjectPath, HashMap<String, Dict>>;
fn fdo_objects(c: &Connection, peer: &str) -> Objects {
    Proxy::new(c, peer.to_owned(), "/org/sensbridge/gatt", "org.freedesktop.DBus.ObjectManager").unwrap().call("GetManagedObjects", &()).unwrap()
}

fn sensor() -> SensorDescriptor {
    SensorDescriptor {
        sensor_id: SensorId(1),
        kind: SensorKind::Temperature,
        name: "sim".into(),
        vendor: None,
        version: None,
        unit: "".into(),
        data_type: DataType::F64,
        channels: vec!["v".into()],
        range_min: None,
        range_max: None,
        resolution: None,
        power_ma: None,
        rates: RateSupport::default(),
        current_rate_hz: None,
        method: AcquisitionMethod::Simulated,
        clock: ClockDomain::LinuxBoottime,
        availability: Availability::Available,
        error: None,
        simulated: true,
    }
}
