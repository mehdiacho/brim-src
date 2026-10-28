//! The last stretch of encoded video, in memory. Samples are dropped from the front once they're
//! older than the length or the ring is over its byte cap, always a whole keyframe group at a time,
//! so what's left starts on a keyframe and any snapshot can be decoded.

use std::collections::VecDeque;
use std::sync::Arc;

/// Media Foundation time: 100 ns units.
pub const SECOND: i64 = 10_000_000;

/// One encoded frame.
#[derive(Clone)]
pub struct Sample {
    pub pts: i64,
    pub dur: i64,
    pub key: bool,
    pub data: Arc<[u8]>,
}

pub struct Ring {
    samples: VecDeque<Sample>,
    bytes: usize,
    pub max_time: i64,
    pub max_bytes: usize,
}

impl Ring {
    pub fn new(max_time: i64, max_bytes: usize) -> Ring {
        Ring { samples: VecDeque::new(), bytes: 0, max_time, max_bytes }
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.bytes = 0;
    }

    /// How much time it holds, from its first frame to the end of its last.
    pub fn span(&self) -> i64 {
        match (self.samples.front(), self.samples.back()) {
            (Some(a), Some(b)) => b.pts + b.dur - a.pts,
            _ => 0,
        }
    }

    /// Adds a frame. Frames before the first keyframe can't be decoded, so they're not kept.
    pub fn push(&mut self, s: Sample) {
        if self.samples.is_empty() && !s.key {
            return;
        }
        self.bytes += s.data.len();
        self.samples.push_back(s);
        self.trim();
    }

    /// Drops whole keyframe groups from the front while the rest is still over the limits. The
    /// newest group always stays.
    fn trim(&mut self) {
        loop {
            // Where the second group starts: dropping the first leaves that.
            let Some(next) = self.samples.iter().skip(1).position(|s| s.key).map(|i| i + 1) else { return };
            let last = self.samples.back().map_or(0, |b| b.pts + b.dur);
            let rest_time = last - self.samples[next].pts;
            let over_time = self.span() > self.max_time && rest_time >= self.max_time;
            let over_bytes = self.bytes > self.max_bytes;
            if !over_time && !over_bytes {
                return;
            }
            for s in self.samples.drain(..next) {
                self.bytes -= s.data.len();
            }
        }
    }

    /// A copy of what it holds (the data itself is shared, not copied), with times starting at 0.
    pub fn snapshot(&self) -> Vec<Sample> {
        let start = self.samples.front().map_or(0, |s| s.pts);
        self.samples.iter().map(|s| Sample { pts: s.pts - start, ..s.clone() }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame every 1/10 s, a keyframe every second, `size` bytes each.
    fn feed(ring: &mut Ring, from: i64, frames: i64, size: usize) {
        for n in from..from + frames {
            ring.push(Sample { pts: n * SECOND / 10, dur: SECOND / 10, key: n % 10 == 0, data: vec![0u8; size].into() });
        }
    }

    #[test]
    fn keeps_the_length_starting_on_a_keyframe() {
        let mut r = Ring::new(3 * SECOND, usize::MAX);
        feed(&mut r, 0, 75, 10);
        let snap = r.snapshot();
        assert!(snap[0].key && snap[0].pts == 0);
        // At least the length, and less than a group more.
        assert!(r.span() >= 3 * SECOND && r.span() < 4 * SECOND, "{}", r.span());
        assert_eq!(r.bytes(), snap.len() * 10);
    }

    #[test]
    fn keeps_to_the_byte_cap() {
        let mut r = Ring::new(100 * SECOND, 250);
        feed(&mut r, 0, 60, 10);
        assert!(r.bytes() <= 250 || r.snapshot().iter().filter(|s| s.key).count() == 1);
        assert!(r.snapshot()[0].key);
    }

    #[test]
    fn a_short_ring_still_snapshots() {
        let mut r = Ring::new(30 * SECOND, usize::MAX);
        assert!(r.snapshot().is_empty());
        // Frames before the first keyframe are dropped.
        r.push(Sample { pts: 0, dur: 1, key: false, data: vec![1].into() });
        assert!(r.snapshot().is_empty());
        feed(&mut r, 3, 15, 1);
        let snap = r.snapshot();
        assert!(snap[0].key && snap[0].pts == 0 && snap.len() == 8);
    }

    #[test]
    fn one_long_group_is_never_dropped() {
        let mut r = Ring::new(SECOND, 5);
        for n in 0..50 {
            r.push(Sample { pts: n * SECOND / 10, dur: SECOND / 10, key: n == 0, data: vec![0u8; 10].into() });
        }
        assert_eq!(r.snapshot().len(), 50);
    }
}
