use crate::guard;
use crate::media::MediaOut;
use sb_core::{now_ns, Event, IncomingFrame, IncomingSound, Node, NodeHandler};
use sb_protocol::*;
use sb_sensor_bridge::{BridgeHost, BridgeServer, RateControl, Status};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

struct Entry {
    control: RateControl,
    demand: Option<f64>,
    /// Outdated handles of a replaced registration must not act on the new one.
    generation: u64,
}

/// Connects sensor sources to the node: stable ids, demand routing, status.
pub struct SensorHub {
    node: OnceLock<Weak<Node>>,
    ids: Mutex<IdMap>,
    entries: Mutex<HashMap<SensorId, Entry>>,
    generation: std::sync::atomic::AtomicU64,
    bridge: Mutex<Option<BridgeServer>>,
    media: Option<MediaOut>,
}

/// Handle a source uses to publish. Dropping it does not remove the sensor.
pub struct SensorHandle {
    hub: Arc<SensorHub>,
    id: SensorId,
    generation: u64,
}

impl SensorHub {
    /// `state_dir` keeps the key-to-id map; `media_dir` receives one socket per
    /// incoming camera or microphone.
    pub fn new(state_dir: &Path, media_dir: Option<PathBuf>) -> std::io::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            node: OnceLock::new(),
            ids: Mutex::new(IdMap::open(state_dir.join("sensor_ids.json"))?),
            entries: Mutex::default(),
            generation: Default::default(),
            bridge: Mutex::new(None),
            media: media_dir.map(MediaOut::new),
        }))
    }

    /// Must be called once, before any source registers.
    pub fn attach(&self, node: &Arc<Node>) {
        let _ = self.node.set(Arc::downgrade(node));
    }

    pub fn set_bridge(&self, b: Option<BridgeServer>) {
        // Dropping a server calls back into the hub, so do it unlocked.
        let old = std::mem::replace(&mut *guard(&self.bridge), b);
        drop(old);
    }

    fn node(&self) -> Result<Arc<Node>, String> {
        self.node.get().and_then(Weak::upgrade).ok_or_else(|| "node is not running".to_owned())
    }

    /// Register or replace the sensor known as `key`. `d.sensor_id` is ignored.
    /// A demand that existed for this key is applied to the new `control`,
    /// which must neither block nor call into the hub.
    pub fn register(self: &Arc<Self>, key: &str, mut d: SensorDescriptor, control: RateControl) -> Result<SensorHandle, String> {
        let node = self.node()?;
        d.sensor_id = guard(&self.ids).get(key)?;
        let id = d.sensor_id;
        let generation = self.generation.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut all = guard(&self.entries);
        let demand = all.get(&id).and_then(|e| e.demand);
        if let Some(r) = demand {
            d.current_rate_hz = Some(control(Some(r))?).filter(|r| *r > 0.0);
            d.availability = Availability::Active;
        }
        all.insert(id, Entry { control, demand, generation });
        drop(all);
        node.upsert_sensor(d).map_err(|e| e.to_string())?;
        Ok(SensorHandle { hub: self.clone(), id, generation })
    }
}

impl NodeHandler for SensorHub {
    fn on_event(&self, e: Event) {
        match &e {
            Event::Connection { device, state, transport, detail } => {
                let why = detail.as_deref().map(|d| format!(": {d}")).unwrap_or_default();
                log::info!("device {} is {state:?} via {transport:?}{why}", device.short());
            }
            Event::Paired { device, .. } => log::info!("paired with {}", device.short()),
            Event::PairingFailed { attempts_left } => log::warn!("pairing attempt failed, {attempts_left} left"),
            Event::StreamClosed { device, stream, .. } => {
                if let Some(m) = &self.media {
                    m.close(*device, *stream);
                }
            }
            _ => log::debug!("{e:?}"),
        }
    }
    fn on_samples(&self, from: DeviceId, stream: StreamId, b: &SampleBatch) {
        if let Some(s) = &*guard(&self.bridge) {
            s.deliver(from, stream, b);
        }
    }
    fn on_frame(&self, f: IncomingFrame<'_>) {
        if let Some(m) = &self.media {
            m.frame(f.from, f.stream, f.keyframe, &f.frame.data);
        }
    }
    fn on_sound(&self, s: IncomingSound<'_>) {
        if let Some(m) = self.media.as_ref().filter(|_| !s.late) {
            m.sound(s.from, s.stream, s.block);
        }
    }
    fn set_sensor_demand(&self, sensor: SensorId, rate: Option<f64>) -> Result<f64, String> {
        let mut all = guard(&self.entries);
        let e = all.get_mut(&sensor).ok_or("sensor is gone")?;
        let r = (e.control)(rate);
        // Remember a refused demand as absent, matching what the node reports.
        e.demand = rate.filter(|_| r.is_ok());
        r
    }
}

impl SensorHandle {
    pub fn id(&self) -> SensorId {
        self.id
    }

    fn current(&self) -> Option<bool> {
        let all = guard(&self.hub.entries);
        all.get(&self.id).filter(|e| e.generation == self.generation).map(|e| e.demand.is_some())
    }

    /// `t_ns` is the acquisition time in the clock the descriptor names.
    pub fn publish(&self, t_ns: u64, accuracy: i8, v: SampleValues) -> Result<(), String> {
        self.hub.node()?.publish(self.id, t_ns, accuracy, v).map_err(|e| e.to_string())
    }

    pub fn set_status(&self, status: Status, message: Option<String>) {
        let (Some(wanted), Ok(node)) = (self.current(), self.hub.node()) else { return };
        let a = match status {
            Status::Faulted => Availability::Faulted,
            Status::Unavailable => Availability::TemporarilyUnavailable,
            Status::Ok if wanted => Availability::Active,
            Status::Ok => Availability::Available,
        };
        if let Err(e) = node.set_sensor_status(self.id, a, message.filter(|_| status != Status::Ok)) {
            log::warn!("sensor {}: {e}", self.id);
        }
    }

    pub fn remove(self) {
        if self.current().is_none() {
            return;
        }
        if let Ok(n) = self.hub.node() {
            let _ = n.remove_sensor(self.id);
        }
        guard(&self.hub.entries).remove(&self.id);
    }
}

/// Lets the bridge server call the hub.
pub(crate) struct HubHost(pub Arc<SensorHub>);

impl BridgeHost for HubHost {
    type Sensor = SensorHandle;
    fn register(&self, key: &str, d: SensorDescriptor, control: RateControl) -> Result<(SensorId, SensorHandle), String> {
        let h = self.0.register(key, d, control)?;
        Ok((h.id, h))
    }
    fn publish(&self, s: &SensorHandle, t_ns: u64, accuracy: i8, v: SampleValues) -> Result<(), String> {
        s.publish(t_ns, accuracy, v)
    }
    fn set_status(&self, s: &SensorHandle, status: Status, message: Option<String>) {
        s.set_status(status, message)
    }
    fn remove(&self, s: SensorHandle) {
        s.remove()
    }
    fn now_ns(&self) -> u64 {
        now_ns()
    }
}

/// Persistent sensor ids, so subscriptions and recordings mean the same sensor
/// after a restart. Ids are never reused for another key.
struct IdMap {
    path: PathBuf,
    ids: BTreeMap<String, u32>,
}

impl IdMap {
    fn open(path: PathBuf) -> std::io::Result<Self> {
        let ids = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| std::io::Error::other(format!("{}: {e}", path.display())))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(e),
        };
        Ok(Self { path, ids })
    }

    fn get(&mut self, key: &str) -> Result<SensorId, String> {
        if let Some(id) = self.ids.get(key) {
            return Ok(SensorId(*id));
        }
        if self.ids.len() >= 10_000 {
            return Err("too many different sensors were registered on this device".into());
        }
        let id = self.ids.values().max().map_or(1, |m| m + 1);
        self.ids.insert(key.to_owned(), id);
        let tmp = self.path.with_extension("tmp");
        let store = || -> std::io::Result<()> {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&serde_json::to_vec_pretty(&self.ids)?)?;
            f.sync_all()?;
            std::fs::rename(&tmp, &self.path)
        };
        if let Err(e) = store() {
            self.ids.remove(key);
            return Err(format!("sensor id could not be stored: {e}"));
        }
        Ok(SensorId(id))
    }
}
