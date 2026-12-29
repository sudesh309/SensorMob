//! JSON Lines over a Unix socket: external processes supply sensors
//! (producers) or receive data from paired devices (consumers).
//! Wire format: docs/SENSOR_BRIDGE_PROTOCOL.md.

mod message;
mod server;

pub use message::{parse_kind, ClientMessage, Register, Role, ServerMessage, Status, BRIDGE_VERSION};
pub use server::{BridgeHost, BridgeServer, RateControl};
