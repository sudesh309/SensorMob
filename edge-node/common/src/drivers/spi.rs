//! SPI devices read with one full-duplex transfer through spidev.

use super::field::{decode_all, Field};
use crate::PolledSensor;
use sb_protocol::*;
use serde::Deserialize;
use spidev::{SpiModeFlags, Spidev, SpidevOptions, SpidevTransfer};
use std::io;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpiConfig {
    pub name: String,
    #[serde(deserialize_with = "super::kind_from_text")]
    pub kind: SensorKind,
    pub unit: String,
    /// e.g. "/dev/spidev0.0"
    pub device: PathBuf,
    pub speed_hz: u32,
    /// SPI mode 0 to 3.
    #[serde(default)]
    pub mode: u8,
    /// Bytes to send; the response has the same length.
    pub transfer: Vec<u8>,
    pub max_rate_hz: f64,
    /// The device is an analog-to-digital converter.
    #[serde(default)]
    pub adc: bool,
    pub fields: Vec<Field>,
}

pub struct SpiSensor {
    cfg: SpiConfig,
    dev: Option<Spidev>,
}

impl SpiSensor {
    pub fn new(cfg: SpiConfig) -> Result<(String, SensorDescriptor, Self), String> {
        let ctx = |e: String| format!("spi sensor {:?}: {e}", cfg.name);
        if cfg.mode > 3 || cfg.speed_hz == 0 || cfg.fields.is_empty() || !(1..=4096).contains(&cfg.transfer.len()) {
            return Err(ctx("needs mode 0 to 3, speed_hz, transfer bytes and fields".into()));
        }
        cfg.fields.iter().try_for_each(|f| f.validate(cfg.transfer.len())).map_err(ctx)?;
        let method = if cfg.adc { AcquisitionMethod::ExternalAdc } else { AcquisitionMethod::LinuxSpi };
        let ch: Vec<&str> = cfg.fields.iter().map(|f| f.channel.as_str()).collect();
        let mut d = super::descriptor(cfg.kind.clone(), cfg.name.clone(), &cfg.unit, &ch, method);
        d.rates.max_hz = Some(cfg.max_rate_hz);
        d.validate().map_err(|e| ctx(e.to_string()))?;
        Ok((format!("spi/{}/{}", cfg.device.display(), cfg.name), d, Self { cfg, dev: None }))
    }
}

impl PolledSensor for SpiSensor {
    fn open(&mut self) -> io::Result<()> {
        let mut dev = Spidev::open(&self.cfg.device)?;
        let mode = [SpiModeFlags::SPI_MODE_0, SpiModeFlags::SPI_MODE_1, SpiModeFlags::SPI_MODE_2, SpiModeFlags::SPI_MODE_3]
            [self.cfg.mode as usize];
        dev.configure(SpidevOptions::new().bits_per_word(8).max_speed_hz(self.cfg.speed_hz).mode(mode))?;
        self.dev = Some(dev);
        Ok(())
    }
    fn read(&mut self) -> io::Result<SampleValues> {
        let dev = self.dev.as_ref().ok_or(io::ErrorKind::NotConnected)?;
        let mut rx = vec![0; self.cfg.transfer.len()];
        dev.transfer(&mut SpidevTransfer::read_write(&self.cfg.transfer, &mut rx))?;
        decode_all(&self.cfg.fields, &rx)
    }
    fn close(&mut self) {
        self.dev = None;
    }
}
