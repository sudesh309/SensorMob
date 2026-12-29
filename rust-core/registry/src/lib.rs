//! Capability registry.
//!
//! [`LocalCapabilities`] is the authoritative description of this device.
//! [`DeviceRegistry`] mirrors remote devices from the updates they send.

use sb_protocol::{
    Availability, CameraDescriptor, Control, DeviceId, DeviceInfo, HealthReport, ProtocolError, SensorDescriptor,
    SensorId, MAX_CAMERAS, MAX_SENSORS,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    #[error("invalid descriptor: {0}")]
    Invalid(#[from] ProtocolError),
    #[error("unknown sensor {0}")]
    UnknownSensor(SensorId),
    #[error("unknown camera {0}")]
    UnknownCamera(u32),
    #[error("unknown device {0}")]
    UnknownDevice(DeviceId),
    #[error("illegal state change {from:?} -> {to:?}")]
    IllegalTransition { from: Availability, to: Availability },
    #[error("capability limit reached")]
    Full,
    #[error("device id does not match the authenticated session")]
    IdentityMismatch,
}

/// Replace the matching entry, or append while below `max`.
fn upsert<T>(list: &mut Vec<T>, item: T, max: usize, same: impl Fn(&T) -> bool) -> Result<(), RegistryError> {
    match list.iter().position(same) {
        Some(i) => list[i] = item,
        None if list.len() >= max => return Err(RegistryError::Full),
        None => list.push(item),
    }
    Ok(())
}

/// This device's own capabilities. Every mutation returns the control message
/// that tells peers about it.
#[derive(Debug, Clone)]
pub struct LocalCapabilities {
    info: DeviceInfo,
}

impl LocalCapabilities {
    pub fn new(info: DeviceInfo) -> Result<Self, RegistryError> {
        info.validate()?;
        Ok(Self { info })
    }

    pub fn snapshot(&self) -> &DeviceInfo {
        &self.info
    }
    pub fn sensor(&self, id: SensorId) -> Option<&SensorDescriptor> {
        self.info.sensors.iter().find(|s| s.sensor_id == id)
    }
    pub fn camera(&self, id: u32) -> Option<&CameraDescriptor> {
        self.info.cameras.iter().find(|c| c.camera_id == id)
    }

    fn bump(&mut self) -> u64 {
        self.info.capability_version += 1;
        self.info.capability_version
    }

    /// Register a sensor or replace its description.
    pub fn upsert_sensor(&mut self, d: SensorDescriptor) -> Result<Control, RegistryError> {
        d.validate()?;
        upsert(&mut self.info.sensors, d.clone(), MAX_SENSORS, |s| s.sensor_id == d.sensor_id)?;
        Ok(Control::SensorUpsert { capability_version: self.bump(), sensor: d })
    }

    /// Change availability; `None` when nothing changed.
    pub fn set_status(
        &mut self,
        id: SensorId,
        to: Availability,
        error: Option<String>,
    ) -> Result<Option<Control>, RegistryError> {
        let mut d = self.sensor(id).ok_or(RegistryError::UnknownSensor(id))?.clone();
        if !d.availability.can_become(to) {
            return Err(RegistryError::IllegalTransition { from: d.availability, to });
        }
        if d.availability == to && d.error == error {
            return Ok(None);
        }
        d.availability = to;
        d.error = error;
        self.upsert_sensor(d).map(Some)
    }

    pub fn set_rate(&mut self, id: SensorId, hz: Option<f64>) -> Result<Option<Control>, RegistryError> {
        let mut d = self.sensor(id).ok_or(RegistryError::UnknownSensor(id))?.clone();
        if d.current_rate_hz == hz {
            return Ok(None);
        }
        d.current_rate_hz = hz;
        self.upsert_sensor(d).map(Some)
    }

    pub fn remove_sensor(&mut self, id: SensorId) -> Result<Control, RegistryError> {
        let i =
            self.info.sensors.iter().position(|s| s.sensor_id == id).ok_or(RegistryError::UnknownSensor(id))?;
        self.info.sensors.remove(i);
        Ok(Control::SensorRemoved { capability_version: self.bump(), sensor_id: id })
    }

    pub fn upsert_camera(&mut self, c: CameraDescriptor) -> Result<Control, RegistryError> {
        c.validate()?;
        upsert(&mut self.info.cameras, c.clone(), MAX_CAMERAS, |x| x.camera_id == c.camera_id)?;
        Ok(Control::CameraUpsert { capability_version: self.bump(), camera: c })
    }

    pub fn remove_camera(&mut self, id: u32) -> Result<Control, RegistryError> {
        let i = self.info.cameras.iter().position(|c| c.camera_id == id).ok_or(RegistryError::UnknownCamera(id))?;
        self.info.cameras.remove(i);
        Ok(Control::CameraRemoved { capability_version: self.bump(), camera_id: id })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ConnectionState {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Reconnecting,
    Failed,
}

/// A remote device as last described by itself.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteDevice {
    pub info: DeviceInfo,
    pub connection: ConnectionState,
    pub health: Option<HealthReport>,
}

#[derive(Debug, Default)]
pub struct DeviceRegistry {
    devices: BTreeMap<DeviceId, RemoteDevice>,
}

impl DeviceRegistry {
    /// Apply a control message from authenticated peer `from`. Returns whether
    /// the registry changed. Stale versions are ignored.
    pub fn apply(&mut self, from: DeviceId, msg: &Control) -> Result<bool, RegistryError> {
        if let Control::Capabilities(info) = msg {
            info.validate()?;
            if info.device_id != from {
                return Err(RegistryError::IdentityMismatch);
            }
            let d = self.devices.entry(from).or_insert_with(|| RemoteDevice {
                info: info.clone(),
                connection: ConnectionState::Connected,
                health: None,
            });
            d.info = info.clone();
            return Ok(true);
        }
        let d = match msg {
            Control::SensorUpsert { .. }
            | Control::SensorRemoved { .. }
            | Control::CameraUpsert { .. }
            | Control::CameraRemoved { .. }
            | Control::Health(_) => self.devices.get_mut(&from).ok_or(RegistryError::UnknownDevice(from))?,
            _ => return Ok(false),
        };
        let current = d.info.capability_version;
        let fresh = |v: &u64| *v > current;
        match msg {
            Control::SensorUpsert { capability_version: v, sensor } if fresh(v) => {
                sensor.validate()?;
                upsert(&mut d.info.sensors, sensor.clone(), MAX_SENSORS, |s| s.sensor_id == sensor.sensor_id)?;
                d.info.capability_version = *v;
            }
            Control::SensorRemoved { capability_version: v, sensor_id } if fresh(v) => {
                d.info.sensors.retain(|s| s.sensor_id != *sensor_id);
                d.info.capability_version = *v;
            }
            Control::CameraUpsert { capability_version: v, camera } if fresh(v) => {
                camera.validate()?;
                upsert(&mut d.info.cameras, camera.clone(), MAX_CAMERAS, |c| c.camera_id == camera.camera_id)?;
                d.info.capability_version = *v;
            }
            Control::CameraRemoved { capability_version: v, camera_id } if fresh(v) => {
                d.info.cameras.retain(|c| c.camera_id != *camera_id);
                d.info.capability_version = *v;
            }
            Control::Health(h) => d.health = Some(h.clone()),
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub fn set_connection(&mut self, id: &DeviceId, c: ConnectionState) {
        if let Some(d) = self.devices.get_mut(id) {
            d.connection = c;
        }
    }
    pub fn get(&self, id: &DeviceId) -> Option<&RemoteDevice> {
        self.devices.get(id)
    }
    pub fn iter(&self) -> impl Iterator<Item = &RemoteDevice> {
        self.devices.values()
    }
    pub fn remove(&mut self, id: &DeviceId) -> Option<RemoteDevice> {
        self.devices.remove(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sb_protocol::*;

    fn info(id: u8) -> DeviceInfo {
        DeviceInfo {
            device_id: DeviceId([id; 16]),
            name: "node".into(),
            kind: DeviceKind::Simulator,
            software_version: "0".into(),
            instance_id: 1,
            capability_version: 1,
            supports_local_recording: false,
            sensors: vec![],
            cameras: vec![],
        }
    }
    fn sensor(id: u32) -> SensorDescriptor {
        SensorDescriptor {
            sensor_id: SensorId(id),
            kind: SensorKind::Temperature,
            name: "t".into(),
            vendor: None,
            version: None,
            unit: "degC".into(),
            data_type: DataType::F32,
            channels: vec!["value".into()],
            range_min: None,
            range_max: None,
            resolution: None,
            power_ma: None,
            rates: RateSupport::default(),
            current_rate_hz: None,
            method: AcquisitionMethod::LinuxHwmon,
            clock: ClockDomain::LinuxBoottime,
            availability: Availability::Available,
            error: None,
            simulated: false,
        }
    }

    #[test]
    fn remote_mirror_follows_local_changes() {
        let id = DeviceId([1; 16]);
        let mut local = LocalCapabilities::new(info(1)).unwrap();
        let mut reg = DeviceRegistry::default();
        reg.apply(id, &Control::Capabilities(local.snapshot().clone())).unwrap();
        let mut updates = vec![local.upsert_sensor(sensor(1)).unwrap(), local.upsert_sensor(sensor(2)).unwrap()];
        updates.push(local.set_status(SensorId(1), Availability::Faulted, Some("bus error".into())).unwrap().unwrap());
        updates.push(local.set_rate(SensorId(2), Some(10.0)).unwrap().unwrap());
        updates.push(local.remove_sensor(SensorId(2)).unwrap());
        for u in &updates {
            assert!(reg.apply(id, u).unwrap());
        }
        assert_eq!(&reg.get(&id).unwrap().info, local.snapshot());
        // Replaying old updates changes nothing.
        for u in &updates {
            assert!(!reg.apply(id, u).unwrap());
        }
        assert_eq!(&reg.get(&id).unwrap().info, local.snapshot());
    }

    #[test]
    fn a_peer_can_only_describe_itself() {
        let mut reg = DeviceRegistry::default();
        assert_eq!(
            reg.apply(DeviceId([2; 16]), &Control::Capabilities(info(1))),
            Err(RegistryError::IdentityMismatch)
        );
        let e = reg.apply(DeviceId([3; 16]), &Control::SensorUpsert { capability_version: 5, sensor: sensor(1) });
        assert!(matches!(e, Err(RegistryError::UnknownDevice(_))));
    }

    #[test]
    fn status_transitions_are_enforced_and_deduplicated() {
        let mut l = LocalCapabilities::new(info(1)).unwrap();
        l.upsert_sensor(SensorDescriptor { availability: Availability::Unsupported, ..sensor(1) }).unwrap();
        assert!(matches!(
            l.set_status(SensorId(1), Availability::Active, None),
            Err(RegistryError::IllegalTransition { .. })
        ));
        l.upsert_sensor(sensor(2)).unwrap();
        assert!(l.set_status(SensorId(2), Availability::Active, None).unwrap().is_some());
        assert!(l.set_status(SensorId(2), Availability::Active, None).unwrap().is_none());
        assert!(l.set_status(SensorId(9), Availability::Active, None).is_err());
    }

    #[test]
    fn capability_count_is_bounded() {
        let mut l = LocalCapabilities::new(info(1)).unwrap();
        for i in 1..=MAX_SENSORS as u32 {
            l.upsert_sensor(sensor(i)).unwrap();
        }
        assert_eq!(l.upsert_sensor(sensor(9999)), Err(RegistryError::Full));
    }
}
