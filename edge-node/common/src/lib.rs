//! Runtime shared by the Raspberry Pi and UNO Q daemons: sensor sources, the
//! producer bridge, Bluetooth, administration and process life cycle.

pub mod admin;
pub mod bluetooth;
pub mod config;
pub mod daemon;
pub mod drivers;
mod host;
mod hub;
mod poll;
mod video;

pub use hub::{SensorHandle, SensorHub};
pub use poll::{spawn_polled, PolledSensor};

/// Shared stop flag; every long-running thread checks it at least twice a second.
pub type Stop = std::sync::Arc<std::sync::atomic::AtomicBool>;

pub(crate) fn guard<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
