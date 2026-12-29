//! NTP-style clock relation between this device and one peer.
//!
//! Offsets satisfy `remote = local + offset`. The estimator never rewrites
//! timestamps; it only offers conversions with an explicit error bound.

use sb_protocol::ClockDomain;
use std::collections::VecDeque;

const WINDOW: usize = 64;
/// Assumed worst-case drift until a measurement exists (crystal tolerance).
const DEFAULT_DRIFT_PPM: f64 = 100.0;
/// Drift is only fitted over at least this much time.
const MIN_DRIFT_SPAN_NS: i64 = 20_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SyncQuality {
    Unsynchronized,
    /// Uncertainty above 20 ms, or few samples.
    Poor,
    /// Uncertainty at most 20 ms.
    Fair,
    /// Uncertainty at most 3 ms with a full measurement history.
    Good,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClockEstimate {
    pub offset_ns: i64,
    /// Hard bound from round-trip time plus drift allowance since measurement.
    pub uncertainty_ns: u64,
    /// `None` until enough history exists to measure it.
    pub drift_ppm: Option<f64>,
    pub quality: SyncQuality,
    pub samples: usize,
    pub remote_domain: ClockDomain,
}

#[derive(Debug, Clone, Copy)]
struct Exchange {
    local_mid: i64,
    offset: i64,
    rtt: i64,
}

/// One estimator per session: a peer reboot starts a new session, and with it
/// a new clock epoch, so old history must not carry over.
#[derive(Debug, Clone)]
pub struct ClockEstimator {
    remote_domain: ClockDomain,
    history: VecDeque<Exchange>,
    rejected: u64,
}

impl ClockEstimator {
    pub fn new(remote_domain: ClockDomain) -> Self {
        Self { remote_domain, history: VecDeque::new(), rejected: 0 }
    }

    /// `t1`/`t4` local send/receive, `t2`/`t3` remote receive/send.
    /// Returns false if the timestamps are impossible and were ignored.
    pub fn add(&mut self, t1: u64, t2: u64, t3: u64, t4: u64) -> bool {
        let to_i = |v: u64| i64::try_from(v).ok();
        let (Some(t1), Some(t2), Some(t3), Some(t4)) = (to_i(t1), to_i(t2), to_i(t3), to_i(t4)) else {
            self.rejected += 1;
            return false;
        };
        let rtt = (t4 - t1) - (t3 - t2);
        if t4 < t1 || t3 < t2 || rtt < 0 {
            self.rejected += 1;
            return false;
        }
        if self.history.len() == WINDOW {
            self.history.pop_front();
        }
        let offset = (((t2 as i128 - t1 as i128) + (t3 as i128 - t4 as i128)) / 2) as i64;
        self.history.push_back(Exchange { local_mid: t1 + (t4 - t1) / 2, offset, rtt });
        true
    }

    pub fn rejected(&self) -> u64 {
        self.rejected
    }

    pub fn last_rtt_ns(&self) -> Option<u64> {
        self.history.back().map(|e| e.rtt as u64)
    }
    pub fn min_rtt_ns(&self) -> Option<u64> {
        self.history.iter().map(|e| e.rtt as u64).min()
    }

    /// Least-squares slope over the exchanges with below-median RTT.
    fn drift_ppm(&self) -> Option<f64> {
        let mut rtts: Vec<_> = self.history.iter().map(|e| e.rtt).collect();
        rtts.sort_unstable();
        let median = *rtts.get(rtts.len() / 2)?;
        let good: Vec<_> = self.history.iter().filter(|e| e.rtt <= median).collect();
        let (first, last) = (good.first()?, good.last()?);
        if good.len() < 8 || last.local_mid - first.local_mid < MIN_DRIFT_SPAN_NS {
            return None;
        }
        let n = good.len() as f64;
        let xs = good.iter().map(|e| (e.local_mid - first.local_mid) as f64);
        let ys = good.iter().map(|e| (e.offset - first.offset) as f64);
        let (mx, my) = (xs.clone().sum::<f64>() / n, ys.clone().sum::<f64>() / n);
        let sxx: f64 = xs.clone().map(|x| (x - mx).powi(2)).sum();
        let sxy: f64 = xs.zip(ys).map(|(x, y)| (x - mx) * (y - my)).sum();
        (sxx > 0.0).then(|| sxy / sxx * 1e6)
    }

    pub fn estimate(&self, now_local: u64) -> Option<ClockEstimate> {
        let now = i64::try_from(now_local).ok()?;
        let drift = self.drift_ppm();
        // Residual drift error after correction; full tolerance before it.
        let slack_ppm = if drift.is_some() { 10.0 } else { DEFAULT_DRIFT_PPM };
        let bound = |e: &Exchange| {
            let age = (now - e.local_mid).max(0) as f64;
            e.rtt as f64 / 2.0 + age * slack_ppm / 1e6
        };
        let best = self.history.iter().min_by(|a, b| bound(a).total_cmp(&bound(b)))?;
        let correction = drift.map_or(0.0, |d| (now - best.local_mid) as f64 * d / 1e6);
        let uncertainty_ns = bound(best).ceil() as u64;
        let n = self.history.len();
        let quality = match uncertainty_ns {
            _ if n < 4 => SyncQuality::Poor,
            0..=3_000_000 => SyncQuality::Good,
            3_000_001..=20_000_000 => SyncQuality::Fair,
            _ => SyncQuality::Poor,
        };
        Some(ClockEstimate {
            offset_ns: best.offset + correction as i64,
            uncertainty_ns,
            drift_ppm: drift,
            quality,
            samples: n,
            remote_domain: self.remote_domain,
        })
    }

    /// Express a remote timestamp on the local clock.
    pub fn remote_to_local(&self, remote: u64, now_local: u64) -> Option<(u64, u64)> {
        let e = self.estimate(now_local)?;
        let local = (remote as i128) - e.offset_ns as i128;
        Some((u64::try_from(local).ok()?, e.uncertainty_ns))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Simulated peer: offset, drift and asymmetric jittery delays.
    fn run(offset: i64, ppm: f64, n: usize, step_ns: u64) -> (ClockEstimator, u64, i64) {
        let mut e = ClockEstimator::new(ClockDomain::LinuxBoottime);
        let remote = |local: u64| (local as f64 + offset as f64 + local as f64 * ppm / 1e6) as u64;
        let mut x = 12345u64;
        let mut jitter = || {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (x >> 40) % 4_000_000
        };
        let mut t = 1_000_000_000;
        for _ in 0..n {
            let (up, down) = (500_000 + jitter(), 500_000 + jitter());
            let (t1, t4) = (t, t + up + 100_000 + down);
            assert!(e.add(t1, remote(t1 + up), remote(t1 + up + 100_000), t4));
            t += step_ns;
        }
        (e, t, remote(t) as i64 - t as i64)
    }

    #[test]
    fn true_offset_is_within_the_reported_bound() {
        for (offset, ppm) in [(5_000_000_000, 0.0), (-900_000_000, 40.0), (0, -60.0)] {
            for n in [1, 4, 20, 100] {
                let (e, now, truth) = run(offset, ppm, n, 1_000_000_000);
                let est = e.estimate(now).unwrap();
                let err = (est.offset_ns - truth).unsigned_abs();
                assert!(err <= est.uncertainty_ns, "n={n} err={err} bound={}", est.uncertainty_ns);
            }
        }
    }

    #[test]
    fn drift_is_measured_once_history_allows() {
        assert!(run(0, 40.0, 5, 1_000_000_000).0.drift_ppm().is_none());
        let d = run(0, 40.0, 64, 10_000_000_000).0.drift_ppm().unwrap();
        assert!((d - 40.0).abs() < 5.0, "{d}");
    }

    #[test]
    fn quality_and_conversion() {
        let mut e = ClockEstimator::new(ClockDomain::McuUptime);
        assert!(e.estimate(0).is_none());
        for i in 0..5u64 {
            let t = i * 1_000_000;
            e.add(t, t + 1000 + 50, t + 1000 + 60, t + 110);
        }
        let est = e.estimate(5_000_000).unwrap();
        assert_eq!((est.offset_ns, est.quality), (1000, SyncQuality::Good));
        assert_eq!(e.remote_to_local(11_000, 5_000_000).unwrap().0, 10_000);
        // Without new exchanges confidence must decay.
        assert_eq!(e.estimate(3_600_000_000_000).unwrap().quality, SyncQuality::Poor);
    }

    #[test]
    fn impossible_timestamps_are_ignored() {
        let mut e = ClockEstimator::new(ClockDomain::LinuxBoottime);
        assert!(!e.add(100, 0, 0, 50));
        assert!(!e.add(0, 10, 5, 100));
        assert!(!e.add(0, 0, 500, 100));
        assert!(!e.add(u64::MAX, 0, 0, u64::MAX));
        assert_eq!(e.rejected(), 4);
    }
}
