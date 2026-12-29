//! Per-session send queue with three traffic classes.
//!
//! * Control: always first; never dropped. Overflow means the peer is not
//!   draining at all, so the caller must close the session.
//! * Sensor: next; drops the oldest batch on overflow (fresh data wins).
//! * Video: GOP-aware. H.264 delta frames are useless without their
//!   references, so on overflow the queued video of that stream is discarded
//!   and everything up to the next keyframe is refused.
//!
//! Sensor traffic could starve video in theory, so one video item is served
//! after `SENSOR_BURST` consecutive sensor items.

use std::collections::{HashSet, VecDeque};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const SENSOR_BURST: u32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SendClass {
    Control,
    Sensor,
    Video,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoTag {
    pub stream: u32,
    /// Keyframe or codec configuration: decodable without earlier frames.
    pub sync: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ClassLimits {
    pub control_items: usize,
    pub sensor_bytes: usize,
    pub video_bytes: usize,
}

impl Default for ClassLimits {
    fn default() -> Self {
        Self { control_items: 1024, sensor_bytes: 1 << 20, video_bytes: 4 << 20 }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SendQueueStats {
    pub control_items: usize,
    pub sensor_bytes: usize,
    pub video_bytes: usize,
    pub sensor_dropped: u64,
    pub video_dropped: u64,
    /// Fullest class, 0..=1000.
    pub fill_permille: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SendItem<T> {
    pub class: SendClass,
    pub item: T,
}

struct State<T> {
    control: VecDeque<T>,
    sensor: VecDeque<(T, usize)>,
    video: VecDeque<(T, usize, VideoTag)>,
    sensor_bytes: usize,
    video_bytes: usize,
    sensor_dropped: u64,
    video_dropped: u64,
    /// Streams refusing delta frames until the next keyframe.
    broken: HashSet<u32>,
    burst: u32,
    closed: bool,
}

pub struct SendQueue<T> {
    state: Mutex<State<T>>,
    ready: Condvar,
    limits: ClassLimits,
}

impl<T> SendQueue<T> {
    pub fn new(limits: ClassLimits) -> Self {
        Self {
            state: Mutex::new(State {
                control: VecDeque::new(),
                sensor: VecDeque::new(),
                video: VecDeque::new(),
                sensor_bytes: 0,
                video_bytes: 0,
                sensor_dropped: 0,
                video_dropped: 0,
                broken: HashSet::new(),
                burst: 0,
                closed: false,
            }),
            ready: Condvar::new(),
            limits,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `false` when the control queue is full or closed: close the session.
    #[must_use]
    pub fn push_control(&self, item: T) -> bool {
        let mut s = self.lock();
        if s.closed || s.control.len() >= self.limits.control_items {
            return false;
        }
        s.control.push_back(item);
        drop(s);
        self.ready.notify_one();
        true
    }

    /// Returns how many older batches were dropped to make room.
    pub fn push_sensor(&self, item: T, bytes: usize) -> u64 {
        let mut s = self.lock();
        if s.closed || bytes > self.limits.sensor_bytes {
            s.sensor_dropped += 1;
            return 1;
        }
        let mut dropped = 0;
        while s.sensor_bytes + bytes > self.limits.sensor_bytes {
            let (_, b) = s.sensor.pop_front().expect("bytes imply items");
            s.sensor_bytes -= b;
            dropped += 1;
        }
        s.sensor_dropped += dropped;
        s.sensor.push_back((item, bytes));
        s.sensor_bytes += bytes;
        drop(s);
        self.ready.notify_one();
        dropped
    }

    /// Returns true when the encoder should produce a keyframe because this
    /// stream just lost its reference chain.
    #[must_use]
    pub fn push_video(&self, item: T, bytes: usize, tag: VideoTag) -> bool {
        let mut s = self.lock();
        if s.closed {
            return false;
        }
        if tag.sync {
            s.broken.remove(&tag.stream);
        } else if s.broken.contains(&tag.stream) {
            s.video_dropped += 1;
            return false;
        }
        if s.video_bytes + bytes > self.limits.video_bytes {
            // Everything queued is stale by now; restart from a sync point.
            let before = s.video.len();
            s.video.retain(|(_, _, t)| t.stream != tag.stream);
            s.video_dropped += (before - s.video.len()) as u64;
            s.video_bytes = s.video.iter().map(|v| v.1).sum();
            if !tag.sync || s.video_bytes + bytes > self.limits.video_bytes {
                s.broken.insert(tag.stream);
                s.video_dropped += 1;
                return true;
            }
        }
        s.video.push_back((item, bytes, tag));
        s.video_bytes += bytes;
        drop(s);
        self.ready.notify_one();
        false
    }

    /// Remove queued media of a closed stream.
    pub fn purge_video(&self, stream: u32) {
        let mut s = self.lock();
        s.video.retain(|v| v.2.stream != stream);
        s.video_bytes = s.video.iter().map(|v| v.1).sum();
        s.broken.remove(&stream);
    }

    pub fn pop(&self, timeout: Duration) -> Option<SendItem<T>> {
        let deadline = Instant::now() + timeout;
        let mut s = self.lock();
        loop {
            if let Some(i) = Self::take(&mut s) {
                return Some(i);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if s.closed || left.is_zero() {
                return None;
            }
            s = self.ready.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Like [`Self::pop`] but leaves video queued. Used while the fragments of
    /// a paced video frame are still going out, so they never delay control.
    pub fn pop_urgent(&self, timeout: Duration) -> Option<SendItem<T>> {
        let deadline = Instant::now() + timeout;
        let mut s = self.lock();
        loop {
            if let Some(item) = s.control.pop_front() {
                return Some(SendItem { class: SendClass::Control, item });
            }
            if let Some((item, b)) = s.sensor.pop_front() {
                s.sensor_bytes -= b;
                return Some(SendItem { class: SendClass::Sensor, item });
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if s.closed || left.is_zero() {
                return None;
            }
            s = self.ready.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    fn take(s: &mut State<T>) -> Option<SendItem<T>> {
        if let Some(item) = s.control.pop_front() {
            return Some(SendItem { class: SendClass::Control, item });
        }
        let video_turn = s.burst >= SENSOR_BURST && !s.video.is_empty();
        if !video_turn {
            if let Some((item, b)) = s.sensor.pop_front() {
                s.sensor_bytes -= b;
                s.burst += 1;
                return Some(SendItem { class: SendClass::Sensor, item });
            }
        }
        s.burst = 0;
        let (item, b, _) = s.video.pop_front()?;
        s.video_bytes -= b;
        Some(SendItem { class: SendClass::Video, item })
    }

    /// Stop accepting items; `pop` drains what is left.
    pub fn close(&self) {
        self.lock().closed = true;
        self.ready.notify_all();
    }
    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    pub fn stats(&self) -> SendQueueStats {
        let s = self.lock();
        let pm = |a: usize, b: usize| (a as u64 * 1000 / b.max(1) as u64) as u32;
        SendQueueStats {
            control_items: s.control.len(),
            sensor_bytes: s.sensor_bytes,
            video_bytes: s.video_bytes,
            sensor_dropped: s.sensor_dropped,
            video_dropped: s.video_dropped,
            fill_permille: pm(s.control.len(), self.limits.control_items)
                .max(pm(s.sensor_bytes, self.limits.sensor_bytes))
                .max(pm(s.video_bytes, self.limits.video_bytes)),
        }
    }
}
