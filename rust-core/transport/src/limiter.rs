use std::collections::HashMap;
use std::hash::Hash;
use std::time::Instant;

/// Token bucket per key with a bounded number of tracked keys.
pub struct RateLimiter<K> {
    burst: f64,
    per_second: f64,
    max_keys: usize,
    buckets: HashMap<K, (f64, Instant)>,
}

impl<K: Hash + Eq + Clone> RateLimiter<K> {
    pub fn new(burst: u32, per_second: f64, max_keys: usize) -> Self {
        Self { burst: burst as f64, per_second, max_keys, buckets: HashMap::new() }
    }

    pub fn allow(&mut self, key: &K, now: Instant) -> bool {
        if !self.buckets.contains_key(key) && self.buckets.len() >= self.max_keys {
            // Forget keys whose bucket has refilled; they carry no state.
            let (burst, rate) = (self.burst, self.per_second);
            self.buckets.retain(|_, (t, at)| *t + now.duration_since(*at).as_secs_f64() * rate < burst);
            if self.buckets.len() >= self.max_keys {
                return false; // under attack: fail closed
            }
        }
        let (tokens, at) = self.buckets.entry(key.clone()).or_insert((self.burst, now));
        *tokens = (*tokens + now.duration_since(*at).as_secs_f64() * self.per_second).min(self.burst);
        *at = now;
        let ok = *tokens >= 1.0;
        if ok {
            *tokens -= 1.0;
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn limits_per_key_refills_and_is_bounded() {
        let mut l = RateLimiter::new(3, 1.0, 2);
        let t = Instant::now();
        assert_eq!((0..5).filter(|_| l.allow(&1, t)).count(), 3);
        assert!(l.allow(&2, t));
        assert!(!l.allow(&3, t), "table full");
        assert!(l.allow(&1, t + Duration::from_secs(1)));
        assert!(l.allow(&3, t + Duration::from_secs(60)));
    }
}
