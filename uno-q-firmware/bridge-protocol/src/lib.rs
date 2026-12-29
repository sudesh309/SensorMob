//! MPU ↔ MCU bridge, Linux side. Sans-I/O: text frames in, text frames out.
//!
//! The CRC detects accidental corruption only. Both processors share one board
//! and one trust domain; network authentication happens on the MPU.

mod frame;
mod link;

pub use frame::{Fault, Frame, FrameError, McuSample, McuSensorInfo, McuValues, Method, Type, MAX_PAYLOAD};
pub use link::{McuEvent, McuHealth, McuLink};
