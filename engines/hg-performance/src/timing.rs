//! Exact tail-mean timing recorder adapted from `horizon-perf-format/src/timing.rs`
//! (commit `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711`, LGPL-3.0-or-later).

use serde::{Deserialize, Serialize};

const MAX_TIMINGS: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimingSummary {
    pub count: u64,
    pub slowest_1pct_ms: f64,
    pub slowest_01pct_ms: f64,
}

#[derive(Default)]
pub struct TimingRecorder {
    times: Vec<f32>,
    incomplete: bool,
}

impl TimingRecorder {
    pub fn record(&mut self, ms: f32) {
        if self.incomplete {
            return;
        }
        if !ms.is_finite() || ms <= 0.0 || self.times.len() == MAX_TIMINGS {
            self.times = Vec::new();
            self.incomplete = true;
            return;
        }
        self.times.push(ms);
    }

    pub fn len(&self) -> usize {
        self.times.len()
    }

    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }

    /// Clears all recorded samples and resets the `incomplete` flag so a new
    /// diagnostic window can be recorded without allocating a fresh recorder.
    pub fn reset(&mut self) {
        self.times.clear();
        self.incomplete = false;
    }

    pub fn snapshot(&self) -> Option<TimingSummary> {
        if self.incomplete || self.times.is_empty() {
            return None;
        }
        let mut sorted = self.times.clone();
        sorted.sort_unstable_by(f32::total_cmp);
        Some(summarize_sorted(&sorted))
    }

    pub fn finish(mut self) -> Option<TimingSummary> {
        if self.incomplete || self.times.is_empty() {
            return None;
        }
        self.times.sort_unstable_by(f32::total_cmp);
        Some(summarize_sorted(&self.times))
    }
}

fn summarize_sorted(times: &[f32]) -> TimingSummary {
    let count = times.len();
    let mean_tail = |divisor: usize| {
        let tail = &times[count - count.div_ceil(divisor)..];
        tail.iter().map(|&ms| f64::from(ms)).sum::<f64>() / tail.len() as f64
    };
    TimingSummary {
        count: count as u64,
        slowest_1pct_ms: mean_tail(100),
        slowest_01pct_ms: mean_tail(1000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tails_average_the_slowest_units_not_percentile_thresholds() {
        let mut recorder = TimingRecorder::default();
        for _ in 0..990 {
            recorder.record(10.0);
        }
        for _ in 0..9 {
            recorder.record(50.0);
        }
        recorder.record(100.0);
        let summary = recorder.finish().unwrap();
        assert_eq!(summary.count, 1000);
        assert_eq!(summary.slowest_1pct_ms, 55.0);
        assert_eq!(summary.slowest_01pct_ms, 100.0);
    }

    #[test]
    fn missing_invalid_or_capped_data_never_produces_partial_lows() {
        assert!(TimingRecorder::default().finish().is_none());
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let mut recorder = TimingRecorder::default();
            recorder.record(10.0);
            recorder.record(bad);
            recorder.record(100.0);
            assert!(recorder.finish().is_none());
        }
    }

    #[test]
    fn reset_clears_samples_and_recovers_from_incomplete_state() {
        let mut recorder = TimingRecorder::default();
        recorder.record(10.0);
        recorder.record(f32::NAN); // marks incomplete
        assert!(recorder.snapshot().is_none());

        recorder.reset();
        assert!(recorder.is_empty());
        recorder.record(4.0);
        recorder.record(8.0);
        let summary = recorder.snapshot().expect("summary after reset");
        assert_eq!(summary.count, 2);
        assert_eq!(summary.slowest_1pct_ms, 8.0);
    }
}
