//! Transport building blocks. A [`Link`] is any ordered, reliable byte
//! stream: TCP, RFCOMM, or BLE packets through [`PacketLink`]. Datagrams (UDP)
//! are an optional fast path next to a link, never a replacement for it.
//!
//! Nothing here is trusted: authentication and encryption happen above.

pub mod backoff;
pub mod congestion;
pub mod discovery;
mod limiter;
mod link;
mod packet;

pub use backoff::Backoff;
pub use congestion::{Pacer, RateController};
pub use limiter::RateLimiter;
pub use link::{
    connect_tcp, link_from_tcp, read_frame, with_deadline, write_frame, Closer, Link, LinkProvider, TransportKind,
    DATAGRAM_MTU, MAX_FRAME,
};
pub use packet::{PacketIo, PacketLink};
