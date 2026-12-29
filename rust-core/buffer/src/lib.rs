//! Bounded queues. Every queue here has a hard item *and* byte limit, a
//! documented overflow policy and counters, so loss is always visible.

mod queue;
mod send;

pub use queue::{BoundedQueue, Overflow, PushOutcome, QueueStats};
pub use send::{ClassLimits, SendClass, SendItem, SendQueue, SendQueueStats, VideoTag};
