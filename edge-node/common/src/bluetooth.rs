//! Accepts SensBridge links over Bluetooth through BlueZ's D-Bus API.
//!
//! Classic: an RFCOMM profile (`org.bluez.ProfileManager1`). Low Energy: a GATT
//! service with one characteristic per direction, using `AcquireWrite` and
//! `AcquireNotify` so that data moves over sockets instead of D-Bus calls.
//!
//! Bluetooth pairing is not required: SensBridge authenticates and encrypts
//! every link itself. One LE phone is served at a time, because BlueZ hands an
//! application one notification socket per characteristic.

use crate::config::Bluetooth as Config;
use crate::{guard, Stop};
use rustix::fs::OFlags;
use sb_core::Node;
use sb_transport::{Link, PacketIo, PacketLink, TransportKind};
use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::blocking::{connection, Connection, Proxy};
use zbus::zvariant::{self, ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{fdo, interface};

pub const RFCOMM_UUID: &str = "7b1f0010-5c2e-4b6a-9d43-2f8e6a1c7d50";
pub const GATT_SERVICE_UUID: &str = "7b1f0001-5c2e-4b6a-9d43-2f8e6a1c7d50";
/// Phone to device: write without response.
pub const GATT_RX_UUID: &str = "7b1f0002-5c2e-4b6a-9d43-2f8e6a1c7d50";
/// Device to phone: notify.
pub const GATT_TX_UUID: &str = "7b1f0003-5c2e-4b6a-9d43-2f8e6a1c7d50";

const PROFILE_PATH: &str = "/org/sensbridge/rfcomm";
const APP_PATH: &str = "/org/sensbridge/gatt";
const SERVICE_PATH: &str = "/org/sensbridge/gatt/service0";
const RX_PATH: &str = "/org/sensbridge/gatt/service0/rx";
const TX_PATH: &str = "/org/sensbridge/gatt/service0/tx";
const ADVERT_PATH: &str = "/org/sensbridge/advertisement";
/// Bytes of an ATT write or notification that are not payload.
const ATT_OVERHEAD: usize = 3;

type Options = HashMap<String, OwnedValue>;

/// `/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF` -> `AA:BB:CC:DD:EE:FF`
fn address(path: &str) -> String {
    path.rsplit_once("/dev_").map_or_else(|| "unknown".into(), |(_, a)| a.replace('_', ":"))
}

fn make_blocking(fd: &OwnedFd) -> io::Result<()> {
    let f = rustix::fs::fcntl_getfl(fd)?;
    rustix::fs::fcntl_setfl(fd, f - OFlags::NONBLOCK)?;
    Ok(())
}

fn shut(fd: &impl AsFd) {
    let _ = rustix::net::shutdown(fd, rustix::net::Shutdown::Both);
}

fn serve(node: &Arc<Node>, link: io::Result<Link>, after: impl FnOnce() + Send + 'static) {
    let node = node.clone();
    let run = move || {
        match link {
            Ok(l) => {
                if let Err(e) = node.accept_link(l) {
                    log::info!("bluetooth link ended: {e}");
                }
            }
            Err(e) => log::warn!("bluetooth link: {e}"),
        }
        after();
    };
    if let Err(e) = std::thread::Builder::new().name("bluetooth-link".into()).spawn(run) {
        log::error!("bluetooth link: {e}");
    }
}

// ---- Classic -------------------------------------------------------------------

struct Profile {
    node: Arc<Node>,
}

fn rfcomm_link(fd: OwnedFd, peer: String) -> io::Result<Link> {
    make_blocking(&fd)?;
    let f = File::from(fd);
    let closer = f.try_clone()?;
    Ok(Link {
        kind: TransportKind::BluetoothClassic,
        peer,
        peer_addr: None,
        reader: Box::new(io::BufReader::new(f.try_clone()?)),
        writer: Box::new(f),
        closer: Arc::new(move || shut(&closer)),
    })
}

#[interface(name = "org.bluez.Profile1")]
impl Profile {
    fn release(&self) {}
    fn new_connection(&self, device: ObjectPath<'_>, fd: zvariant::OwnedFd, _properties: Options) {
        serve(&self.node, rfcomm_link(fd.into(), address(&device)), || {});
    }
    fn request_disconnection(&self, _device: ObjectPath<'_>) {}
}

// ---- Low Energy ----------------------------------------------------------------

/// SOCK_SEQPACKET sockets from BlueZ keep packet boundaries.
struct GattIo {
    rx: OwnedFd,
    tx: OwnedFd,
    max: usize,
}

impl PacketIo for GattIo {
    fn max_packet(&self) -> usize {
        self.max
    }
    fn send(&self, p: &[u8]) -> io::Result<()> {
        match rustix::io::retry_on_intr(|| rustix::net::send(&self.tx, p, rustix::net::SendFlags::NOSIGNAL))? {
            n if n == p.len() => Ok(()),
            _ => Err(io::Error::other("packet was cut")),
        }
    }
    fn recv(&self) -> io::Result<Vec<u8>> {
        let mut b = vec![0; 1024];
        let n = rustix::io::retry_on_intr(|| rustix::io::read(&self.rx, &mut b))?;
        b.truncate(n);
        Ok(b)
    }
    fn close(&self) {
        shut(&self.rx);
        shut(&self.tx);
    }
}

struct Half {
    device: Option<String>,
    fd: OwnedFd,
    mtu: u16,
}

#[derive(Default)]
struct Halves {
    rx: Option<Half>,
    tx: Option<Half>,
    busy: bool,
}

#[derive(Clone)]
struct Gatt {
    node: Arc<Node>,
    halves: Arc<Mutex<Halves>>,
}

impl Gatt {
    /// Create the socket pair for one direction; BlueZ gets the other end.
    fn acquire(&self, options: Options, receive: bool) -> fdo::Result<(zvariant::OwnedFd, u16)> {
        let failed = |e: &dyn std::fmt::Display| fdo::Error::Failed(e.to_string());
        let device = options.get("device").and_then(|v| ObjectPath::try_from(&**v).ok()).map(|p| address(&p));
        // 23 is the smallest ATT MTU, valid on every link.
        let mtu = options.get("mtu").and_then(|v| u16::try_from(&**v).ok()).unwrap_or(23).max(23);
        let mut h = guard(&self.halves);
        if h.busy {
            return Err(failed(&"another phone is connected"));
        }
        let flags = rustix::net::SocketFlags::CLOEXEC;
        let (ours, theirs) = rustix::net::socketpair(rustix::net::AddressFamily::UNIX, rustix::net::SocketType::SEQPACKET, flags, None)
            .map_err(|e| failed(&e))?;
        rustix::io::ioctl_fionbio(&theirs, true).map_err(|e| failed(&e))?;
        let half = Half { device, fd: ours, mtu };
        *(if receive { &mut h.rx } else { &mut h.tx }) = Some(half);
        match (h.rx.take(), h.tx.take()) {
            (Some(rx), Some(tx)) if rx.device.is_none() || tx.device.is_none() || rx.device == tx.device => {
                h.busy = true;
                let peer = rx.device.or(tx.device).unwrap_or_else(|| "unknown".into());
                let io = GattIo { rx: rx.fd, tx: tx.fd, max: rx.mtu.min(tx.mtu) as usize - ATT_OVERHEAD };
                let halves = self.halves.clone();
                serve(&self.node, PacketLink::into_link(Arc::new(io), TransportKind::BluetoothLe, peer), move || {
                    guard(&halves).busy = false;
                });
            }
            // Keep waiting. A half of another phone is stale: that phone left.
            (rx, tx) => (h.rx, h.tx) = (rx.filter(|_| receive || tx.is_none()), tx.filter(|_| !receive)),
        }
        Ok((zvariant::OwnedFd::from(theirs), mtu))
    }
}

struct Service;
#[interface(name = "org.bluez.GattService1")]
impl Service {
    #[zbus(property, name = "UUID")]
    fn uuid(&self) -> &str {
        GATT_SERVICE_UUID
    }
    #[zbus(property)]
    fn primary(&self) -> bool {
        true
    }
}

struct Rx(Gatt);
#[interface(name = "org.bluez.GattCharacteristic1")]
impl Rx {
    fn acquire_write(&self, options: Options) -> fdo::Result<(zvariant::OwnedFd, u16)> {
        self.0.acquire(options, true)
    }
    #[zbus(property, name = "UUID")]
    fn uuid(&self) -> &str {
        GATT_RX_UUID
    }
    #[zbus(property)]
    fn service(&self) -> ObjectPath<'_> {
        ObjectPath::from_static_str_unchecked(SERVICE_PATH)
    }
    #[zbus(property)]
    fn flags(&self) -> Vec<&str> {
        vec!["write-without-response"]
    }
    /// The presence of this property announces `AcquireWrite`.
    #[zbus(property)]
    fn write_acquired(&self) -> bool {
        let h = guard(&self.0.halves);
        h.busy || h.rx.is_some()
    }
}

struct Tx(Gatt);
#[interface(name = "org.bluez.GattCharacteristic1")]
impl Tx {
    fn acquire_notify(&self, options: Options) -> fdo::Result<(zvariant::OwnedFd, u16)> {
        self.0.acquire(options, false)
    }
    #[zbus(property, name = "UUID")]
    fn uuid(&self) -> &str {
        GATT_TX_UUID
    }
    #[zbus(property)]
    fn service(&self) -> ObjectPath<'_> {
        ObjectPath::from_static_str_unchecked(SERVICE_PATH)
    }
    #[zbus(property)]
    fn flags(&self) -> Vec<&str> {
        vec!["notify"]
    }
    #[zbus(property)]
    fn notify_acquired(&self) -> bool {
        let h = guard(&self.0.halves);
        h.busy || h.tx.is_some()
    }
}

struct Advertisement;
#[interface(name = "org.bluez.LEAdvertisement1")]
impl Advertisement {
    fn release(&self) {}
    #[zbus(property, name = "Type")]
    fn kind(&self) -> &str {
        "peripheral"
    }
    #[zbus(property, name = "ServiceUUIDs")]
    fn service_uuids(&self) -> Vec<&str> {
        vec![GATT_SERVICE_UUID]
    }
}

// ---- Registration --------------------------------------------------------------

/// Offer the configured Bluetooth services until `stop`, across restarts of
/// BlueZ. `bus` is a D-Bus address; `None` means the system bus.
pub fn start(cfg: Config, node: Arc<Node>, stop: Stop, bus: Option<String>) -> io::Result<()> {
    if !cfg.classic && !cfg.low_energy {
        return Ok(());
    }
    std::thread::Builder::new().name("bluetooth".into()).spawn(move || {
        let mut told = false;
        while !stop.load(Ordering::Relaxed) {
            match run(&cfg, &node, &stop, bus.as_deref()) {
                Ok(()) => told = false,
                Err(e) => {
                    if !std::mem::replace(&mut told, true) {
                        log::warn!("bluetooth is unavailable: {e}; retrying");
                    }
                }
            }
            for _ in 0..20 {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    })?;
    Ok(())
}

fn run(cfg: &Config, node: &Arc<Node>, stop: &Stop, bus: Option<&str>) -> zbus::Result<()> {
    let b = match bus {
        Some(a) => connection::Builder::address(a)?,
        None => connection::Builder::system()?,
    };
    let gatt = Gatt { node: node.clone(), halves: Arc::default() };
    let c = b
        .serve_at(PROFILE_PATH, Profile { node: node.clone() })?
        .serve_at(APP_PATH, fdo::ObjectManager)?
        .serve_at(SERVICE_PATH, Service)?
        .serve_at(RX_PATH, Rx(gatt.clone()))?
        .serve_at(TX_PATH, Tx(gatt))?
        .serve_at(ADVERT_PATH, Advertisement)?
        .build()?;
    let owner = || -> Option<String> {
        let p = zbus::blocking::fdo::DBusProxy::new(&c).ok()?;
        Some(p.get_name_owner("org.bluez".try_into().ok()?).ok()?.to_string())
    };
    let first = owner().ok_or_else(|| zbus::Error::Failure("BlueZ is not running".into()))?;
    if cfg.classic {
        register_profile(&c, cfg.rfcomm_channel)?;
        log::info!("bluetooth classic service registered");
    }
    if cfg.low_energy {
        let adapter = find_adapter(&c, cfg.adapter.as_deref())?;
        let none: HashMap<&str, Value<'_>> = HashMap::new();
        let app = ObjectPath::try_from(APP_PATH)?;
        let ad = ObjectPath::try_from(ADVERT_PATH)?;
        Proxy::new(&c, "org.bluez", &adapter, "org.bluez.GattManager1")?.call::<_, _, ()>("RegisterApplication", &(app, &none))?;
        Proxy::new(&c, "org.bluez", &adapter, "org.bluez.LEAdvertisingManager1")?
            .call::<_, _, ()>("RegisterAdvertisement", &(ad, &none))?;
        log::info!("bluetooth low energy service registered on {}", adapter.as_str());
    }
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(500));
        if owner().as_ref() != Some(&first) {
            return Err(zbus::Error::Failure("BlueZ restarted".into()));
        }
    }
    Ok(()) // dropping the connection unregisters everything
}

fn register_profile(c: &Connection, channel: Option<u16>) -> zbus::Result<()> {
    let mut o: HashMap<&str, Value<'_>> = HashMap::from([
        ("Name", "SensBridge".into()),
        ("Role", "server".into()),
        ("RequireAuthentication", false.into()),
        ("RequireAuthorization", false.into()),
    ]);
    if let Some(ch) = channel {
        o.insert("Channel", ch.into());
    }
    let path = ObjectPath::try_from(PROFILE_PATH)?;
    Proxy::new(c, "org.bluez", "/org/bluez", "org.bluez.ProfileManager1")?.call("RegisterProfile", &(path, RFCOMM_UUID, o))
}

/// The first adapter able to act as an LE peripheral, or the named one.
fn find_adapter(c: &Connection, name: Option<&str>) -> zbus::Result<OwnedObjectPath> {
    let m = zbus::blocking::fdo::ObjectManagerProxy::new(c, "org.bluez", "/")?;
    m.get_managed_objects()?
        .into_iter()
        .filter(|(p, i)| {
            i.keys().any(|k| k.as_str() == "org.bluez.LEAdvertisingManager1") && name.is_none_or(|n| p.as_str().rsplit('/').next() == Some(n))
        })
        .map(|(p, _)| p)
        .min_by(|a, b| a.as_str().cmp(b.as_str()))
        .ok_or_else(|| zbus::Error::Failure("no adapter with low energy advertising".into()))
}
