//! Loss-based video rate control and datagram pacing.

use std::time::{Duration, Instant};

/// Additive-increase / multiplicative-decrease controller driven by receiver
/// loss reports and local queue pressure. Thresholds follow the loss-based
/// half of Google Congestion Control: >10 % backs off, <2 % probes upward.
#[derive(Debug, Clone)]
pub struct RateController {
    min_bps: u32,
    max_bps: u32,
    target_bps: f64,
}

impl RateController {
    pub fn new(min_bps: u32, max_bps: u32) -> Self {
        let min_bps = min_bps.min(max_bps).max(1);
        Self { min_bps, max_bps, target_bps: max_bps as f64 }
    }

    pub fn target_bps(&self) -> u32 {
        self.target_bps as u32
    }

    /// Feed one report interval; returns the new target if it changed by
    /// more than 5 %, which is worth reconfiguring an encoder for.
    pub fn on_report(&mut self, received: u64, missing: u64, queue_permille: u32) -> Option<u32> {
        let before = self.target_bps;
        let total = received + missing;
        let loss = if total == 0 { 0.0 } else { missing as f64 / total as f64 };
        if loss > 0.10 {
            self.target_bps *= 1.0 - 0.5 * loss;
        } else if queue_permille > 500 {
            self.target_bps *= 0.85;
        } else if loss < 0.02 && total > 0 {
            self.target_bps *= 1.08;
        }
        self.target_bps = self.target_bps.clamp(self.min_bps as f64, self.max_bps as f64);
        let changed = (self.target_bps - before).abs() / before > 0.05;
        changed.then_some(self.target_bps as u32)
    }
}

/// Spreads the fragments of a large frame over time so that a keyframe does
/// not overflow access-point or socket buffers in one burst.
#[derive(Debug)]
pub struct Pacer {
    bytes_per_second: f64,
    burst: f64,
    tokens: f64,
    at: Instant,
}

impl Pacer {
    pub fn new(bytes_per_second: f64, burst: usize) -> Self {
        Self { bytes_per_second, burst: burst as f64, tokens: burst as f64, at: Instant::now() }
    }

    pub fn set_rate(&mut self, bytes_per_second: f64) {
        self.bytes_per_second = bytes_per_second.max(1.0);
    }

    /// Account for `bytes` and return how long to wait before sending them.
    pub fn reserve(&mut self, bytes: usize, now: Instant) -> Duration {
        self.tokens =
            (self.tokens + now.duration_since(self.at).as_secs_f64() * self.bytes_per_second).min(self.burst);
        self.at = now;
        self.tokens -= bytes as f64;
        if self.tokens >= 0.0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64(-self.tokens / self.bytes_per_second)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backs_off_on_loss_and_recovers() {
        let mut c = RateController::new(500_000, 8_000_000);
        assert_eq!(c.on_report(1000, 0, 0), None, "already at the maximum");
        let after = c.on_report(700, 300, 0).unwrap();
        assert!((6_500_000..7_000_000).contains(&after));
        for _ in 0..50 {
            c.on_report(100, 100, 0);
        }
        assert_eq!(c.target_bps(), 500_000);
        assert_eq!(c.on_report(95, 5, 0), None, "moderate loss holds");
        assert!(c.on_report(100, 0, 0).is_some());
        for _ in 0..50 {
            c.on_report(100, 0, 0);
        }
        assert_eq!(c.target_bps(), 8_000_000);
        assert!(c.on_report(100, 0, 900).is_some(), "local queue pressure also backs off");
    }

    #[test]
    fn no_data_is_not_mistaken_for_a_clean_link() {
        let mut c = RateController::new(1, 1000);
        c.on_report(0, 100, 0);
        let t = c.target_bps();
        c.on_report(0, 0, 0);
        assert_eq!(c.target_bps(), t);
    }

    #[test]
    fn pacer_enforces_average_rate() {
        let mut p = Pacer::new(1_000_000.0, 10_000);
        let t = Instant::now();
        assert_eq!(p.reserve(10_000, t), Duration::ZERO);
        let w = p.reserve(100_000, t);
        assert!((w.as_secs_f64() - 0.1).abs() < 0.001, "{w:?}");
        assert_eq!(p.reserve(1000, t + Duration::from_millis(200)), Duration::ZERO);
    }
}
