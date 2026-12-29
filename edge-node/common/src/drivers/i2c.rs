//! Register-based I2C devices through i2c-dev, described by configuration.

use super::field::{decode_all, Field};
use crate::PolledSensor;
use i2cdev::core::{I2CMessage, I2CTransfer};
use i2cdev::linux::{LinuxI2CBus, LinuxI2CMessage};
use sb_protocol::*;
use serde::Deserialize;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct I2cConfig {
    pub name: String,
    #[serde(deserialize_with = "super::kind_from_text")]
    pub kind: SensorKind,
    pub unit: String,
    /// e.g. "/dev/i2c-1"
    pub bus: PathBuf,
    /// 7-bit address.
    pub address: u16,
    /// Written once when the sensor is switched on.
    #[serde(default)]
    pub init: Vec<Vec<u8>>,
    /// Written before every reading, e.g. to start a conversion.
    #[serde(default)]
    pub trigger: Vec<Vec<u8>>,
    /// Conversion time after `trigger`.
    #[serde(default)]
    pub trigger_delay_us: u64,
    /// Written once when the sensor is switched off.
    #[serde(default)]
    pub shutdown: Vec<Vec<u8>>,
    /// Bytes sent before reading, normally the register address.
    pub register: Vec<u8>,
    pub length: usize,
    pub max_rate_hz: f64,
    /// The device is an analog-to-digital converter.
    #[serde(default)]
    pub adc: bool,
    pub fields: Vec<Field>,
}

/// The two transactions the driver needs; lets tests replace the bus.
pub trait Bus: Send {
    fn write(&mut self, address: u16, data: &[u8]) -> io::Result<()>;
    /// Write, repeated start, read.
    fn write_read(&mut self, address: u16, out: &[u8], into: &mut [u8]) -> io::Result<()>;
}

impl Bus for LinuxI2CBus {
    fn write(&mut self, address: u16, data: &[u8]) -> io::Result<()> {
        self.transfer(&mut [LinuxI2CMessage::write(data).with_address(address)])?;
        Ok(())
    }
    fn write_read(&mut self, address: u16, out: &[u8], into: &mut [u8]) -> io::Result<()> {
        self.transfer(&mut [
            LinuxI2CMessage::write(out).with_address(address),
            LinuxI2CMessage::read(into).with_address(address),
        ])?;
        Ok(())
    }
}

type OpenBus = Box<dyn Fn() -> io::Result<Box<dyn Bus>> + Send>;

pub struct I2cSensor {
    cfg: I2cConfig,
    open_bus: OpenBus,
    bus: Option<Box<dyn Bus>>,
}

impl I2cSensor {
    pub fn new(cfg: I2cConfig) -> Result<(String, SensorDescriptor, Self), String> {
        let path = cfg.bus.clone();
        Self::with_bus(cfg, Box::new(move || Ok(Box::new(LinuxI2CBus::new(&path)?))))
    }

    pub fn with_bus(cfg: I2cConfig, open_bus: OpenBus) -> Result<(String, SensorDescriptor, Self), String> {
        let ctx = |e: String| format!("i2c sensor {:?}: {e}", cfg.name);
        if !(0x08..=0x77).contains(&cfg.address) {
            return Err(ctx("address must be 0x08 to 0x77".into()));
        }
        if !(1..=256).contains(&cfg.length) || cfg.fields.is_empty() || cfg.register.is_empty() {
            return Err(ctx("needs register, fields and a length of 1 to 256".into()));
        }
        cfg.fields.iter().try_for_each(|f| f.validate(cfg.length)).map_err(ctx)?;
        let method = if cfg.adc { AcquisitionMethod::ExternalAdc } else { AcquisitionMethod::LinuxI2c };
        let ch: Vec<&str> = cfg.fields.iter().map(|f| f.channel.as_str()).collect();
        let mut d = super::descriptor(cfg.kind.clone(), cfg.name.clone(), &cfg.unit, &ch, method);
        d.rates.max_hz = Some(cfg.max_rate_hz);
        d.validate().map_err(|e| ctx(e.to_string()))?;
        Ok((format!("i2c/{}/{:#04x}/{}", cfg.bus.display(), cfg.address, cfg.name), d, Self { cfg, open_bus, bus: None }))
    }
}

impl PolledSensor for I2cSensor {
    fn open(&mut self) -> io::Result<()> {
        let mut b = (self.open_bus)()?;
        self.cfg.init.iter().try_for_each(|w| b.write(self.cfg.address, w))?;
        self.bus = Some(b);
        Ok(())
    }
    fn read(&mut self) -> io::Result<SampleValues> {
        let c = &self.cfg;
        let b = self.bus.as_mut().ok_or(io::ErrorKind::NotConnected)?;
        c.trigger.iter().try_for_each(|w| b.write(c.address, w))?;
        if c.trigger_delay_us > 0 {
            std::thread::sleep(Duration::from_micros(c.trigger_delay_us));
        }
        let mut data = vec![0; c.length];
        b.write_read(c.address, &c.register, &mut data)?;
        decode_all(&c.fields, &data)
    }
    fn close(&mut self) {
        if let Some(mut b) = self.bus.take() {
            for w in &self.cfg.shutdown {
                if let Err(e) = b.write(self.cfg.address, w) {
                    log::warn!("i2c sensor {:?} did not switch off: {e}", self.cfg.name);
                }
            }
        }
    }
}
