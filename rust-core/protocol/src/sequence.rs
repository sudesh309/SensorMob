//! Per-stream duplicate, reordering and loss accounting.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SequenceVerdict {
    /// Next expected number, or first message.
    InOrder,
    /// Newer than expected; `missing` numbers were skipped.
    Gap { missing: u64 },
    /// Older than the newest but not seen before.
    Late,
    Duplicate,
    /// So old that it can no longer be classified; treat as duplicate.
    TooOld,
}

impl SequenceVerdict {
    pub fn is_new(self) -> bool {
        !matches!(self, Self::Duplicate | Self::TooOld)
    }
}

/// Tracks the newest number plus a 128-entry history bitmap.
#[derive(Debug, Clone, Default)]
pub struct SequenceTracker {
    highest: Option<u64>,
    seen: u128,
    received: u64,
    missing: u64,
    duplicates: u64,
}

impl SequenceTracker {
    pub fn observe(&mut self, seq: u64) -> SequenceVerdict {
        let Some(h) = self.highest else {
            self.highest = Some(seq);
            self.seen = 1;
            self.received = 1;
            return SequenceVerdict::InOrder;
        };
        if seq > h {
            let step = seq - h;
            self.seen = if step >= 128 { 1 } else { self.seen << step | 1 };
            self.highest = Some(seq);
            self.received += 1;
            self.missing += step - 1;
            return if step == 1 { SequenceVerdict::InOrder } else { SequenceVerdict::Gap { missing: step - 1 } };
        }
        let back = h - seq;
        if back >= 128 {
            self.duplicates += 1;
            return SequenceVerdict::TooOld;
        }
        if self.seen >> back & 1 == 1 {
            self.duplicates += 1;
            return SequenceVerdict::Duplicate;
        }
        self.seen |= 1 << back;
        self.received += 1;
        self.missing = self.missing.saturating_sub(1);
        SequenceVerdict::Late
    }

    pub fn received(&self) -> u64 {
        self.received
    }
    /// Numbers skipped and not (yet) filled in by late arrivals.
    pub fn missing(&self) -> u64 {
        self.missing
    }
    pub fn duplicates(&self) -> u64 {
        self.duplicates
    }
    pub fn highest(&self) -> Option<u64> {
        self.highest
    }
}

#[cfg(test)]
mod tests {
    use super::{SequenceTracker, SequenceVerdict::*};

    #[test]
    fn classifies() {
        let mut t = SequenceTracker::default();
        assert_eq!(t.observe(10), InOrder);
        assert_eq!(t.observe(11), InOrder);
        assert_eq!(t.observe(14), Gap { missing: 2 });
        assert_eq!(t.observe(12), Late);
        assert_eq!(t.observe(12), Duplicate);
        assert_eq!(t.missing(), 1);
        // 9 predates the first message: new data, never counted as missing.
        assert_eq!(t.observe(500), Gap { missing: 485 });
        assert_eq!(t.observe(14), TooOld);
        assert_eq!(t.observe(499), Late);
        assert_eq!(t.received(), 6);
    }
}
