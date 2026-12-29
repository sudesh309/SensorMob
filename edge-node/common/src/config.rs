use crate::drivers::{gpio::GpioConfig, i2c::I2cConfig, spi::SpiConfig, uart::UartConfig};
use serde::Deserialize;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// Shown to users. Default: the host name.
    pub name: Option<String>,
    pub listen: SocketAddr,
    /// Answer discovery queries on UDP port 47800.
    pub discovery: bool,
    /// Identity key, trusted devices and sensor ids. Mode 0700.
    pub state_dir: PathBuf,
    /// Sockets.
    pub runtime_dir: PathBuf,
    pub recordings_dir: PathBuf,
    pub permissions: Permissions,
    pub recording: Recording,
    pub bluetooth: Bluetooth,
    pub sources: Sources,
    pub gpio: Vec<GpioConfig>,
    pub i2c: Vec<I2cConfig>,
    pub spi: Vec<SpiConfig>,
    pub uart: Vec<UartConfig>,
    /// UNO Q only.
    pub mcu: Option<Mcu>,
}

/// What a paired phone may do.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Permissions {
    pub read_sensors: bool,
    pub configure_sensors: bool,
    pub control_recording: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhenFull {
    Stop,
    DropVideo,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Recording {
    /// Free space that recording never uses.
    pub keep_free_mb: u64,
    pub when_full: WhenFull,
    pub queue_mb: usize,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Bluetooth {
    pub classic: bool,
    pub low_energy: bool,
    pub adapter: Option<String>,
    pub rfcomm_channel: Option<u16>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Sources {
    /// Discover temperatures, voltages, fans, ... reported by the kernel.
    pub hwmon: bool,
    pub iio: bool,
    /// Accept external producers and consumers on a local socket.
    pub bridge: bool,
    /// Add clearly marked simulated sensors. For tests and demonstrations.
    pub simulated: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Mcu {
    pub router_socket: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            name: None,
            listen: SocketAddr::from(([0, 0, 0, 0], 47801)),
            discovery: true,
            state_dir: "/var/lib/sensbridge".into(),
            runtime_dir: "/run/sensbridge".into(),
            recordings_dir: "/var/lib/sensbridge/recordings".into(),
            permissions: Default::default(),
            recording: Default::default(),
            bluetooth: Default::default(),
            sources: Default::default(),
            gpio: vec![],
            i2c: vec![],
            spi: vec![],
            uart: vec![],
            mcu: None,
        }
    }
}
impl Default for Permissions {
    fn default() -> Self {
        Self { read_sensors: true, configure_sensors: true, control_recording: true }
    }
}
impl Default for Recording {
    fn default() -> Self {
        Self { keep_free_mb: 500, when_full: WhenFull::Stop, queue_mb: 32 }
    }
}
impl Default for Sources {
    fn default() -> Self {
        Self { hwmon: true, iio: true, bridge: true, simulated: false }
    }
}
impl Default for Mcu {
    fn default() -> Self {
        Self { router_socket: "/var/run/arduino-router.sock".into() }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }
}
