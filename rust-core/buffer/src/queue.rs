use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overflow {
    /// Make room by discarding the oldest entries.
    DropOldest,
    /// Refuse the new entry.
    RejectNew,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Queued,
    /// Queued, after discarding this many older entries.
    Displaced(usize),
    Rejected,
    Closed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueueStats {
    pub len: usize,
    pub bytes: usize,
    pub high_water_bytes: usize,
    pub pushed: u64,
    pub dropped: u64,
    pub capacity_bytes: usize,
}

struct State<T> {
    items: VecDeque<(T, usize)>,
    bytes: usize,
    high_water: usize,
    pushed: u64,
    dropped: u64,
    closed: bool,
}

/// Multi-producer, multi-consumer bounded FIFO. `push` never blocks.
pub struct BoundedQueue<T> {
    state: Mutex<State<T>>,
    ready: Condvar,
    max_items: usize,
    max_bytes: usize,
    policy: Overflow,
}

impl<T> BoundedQueue<T> {
    pub fn new(max_items: usize, max_bytes: usize, policy: Overflow) -> Self {
        assert!(max_items > 0 && max_bytes > 0);
        Self {
            state: Mutex::new(State {
                items: VecDeque::new(),
                bytes: 0,
                high_water: 0,
                pushed: 0,
                dropped: 0,
                closed: false,
            }),
            ready: Condvar::new(),
            max_items,
            max_bytes,
            policy,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn push(&self, item: T, bytes: usize) -> PushOutcome {
        let mut s = self.lock();
        if s.closed {
            return PushOutcome::Closed;
        }
        let full = |s: &State<T>| s.items.len() >= self.max_items || s.bytes + bytes > self.max_bytes;
        let mut displaced = 0;
        if bytes > self.max_bytes || (full(&s) && self.policy == Overflow::RejectNew) {
            s.dropped += 1;
            return PushOutcome::Rejected;
        }
        while full(&s) {
            let (_, b) = s.items.pop_front().expect("full implies non-empty");
            s.bytes -= b;
            s.dropped += 1;
            displaced += 1;
        }
        s.items.push_back((item, bytes));
        s.bytes += bytes;
        s.pushed += 1;
        s.high_water = s.high_water.max(s.bytes);
        drop(s);
        self.ready.notify_one();
        if displaced == 0 {
            PushOutcome::Queued
        } else {
            PushOutcome::Displaced(displaced)
        }
    }

    pub fn try_pop(&self) -> Option<T> {
        let mut s = self.lock();
        let (t, b) = s.items.pop_front()?;
        s.bytes -= b;
        Some(t)
    }

    /// Wait up to `timeout`. `None` means timeout, or closed and drained.
    pub fn pop(&self, timeout: Duration) -> Option<T> {
        let deadline = Instant::now() + timeout;
        let mut s = self.lock();
        loop {
            if let Some((t, b)) = s.items.pop_front() {
                s.bytes -= b;
                return Some(t);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if s.closed || left.is_zero() {
                return None;
            }
            s = self.ready.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Refuse new entries; queued entries can still be drained.
    pub fn close(&self) {
        self.lock().closed = true;
        self.ready.notify_all();
    }

    pub fn is_drained(&self) -> bool {
        let s = self.lock();
        s.closed && s.items.is_empty()
    }

    pub fn stats(&self) -> QueueStats {
        let s = self.lock();
        QueueStats {
            len: s.items.len(),
            bytes: s.bytes,
            high_water_bytes: s.high_water,
            pushed: s.pushed,
            dropped: s.dropped,
            capacity_bytes: self.max_bytes,
        }
    }
}
