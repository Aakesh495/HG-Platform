//! Bounded slow-event ring adapted from `horizon-perf-format/src/slow.rs`
//! (commit `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711`, LGPL-3.0-or-later).

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Maximum slow events retained in memory.
pub const SLOW_RING_CAPACITY: usize = 256;
/// Largest spans retained per slow event.
pub const SLOW_TOP_SPANS: usize = 8;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlowSpan {
    pub name: String,
    pub wall_ms: f32,
    pub cpu_ms: Option<f32>,
    pub depth: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlowRecord {
    pub label: String,
    pub t_secs: f64,
    pub counter: u64,
    pub wall_ms: f32,
    pub cpu_ms: Option<f32>,
    pub top: Vec<SlowSpan>,
}

/// Retains the last 256 events over `threshold_ms`, each with its 8 largest spans.
pub struct SlowRing {
    threshold_ms: f32,
    events: VecDeque<SlowRecord>,
}

impl SlowRing {
    pub fn new(threshold_ms: f32) -> Self {
        Self {
            threshold_ms,
            events: VecDeque::with_capacity(SLOW_RING_CAPACITY),
        }
    }

    pub fn threshold_ms(&self) -> f32 {
        self.threshold_ms
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn offer(&mut self, mut event: SlowRecord) -> bool {
        if event.wall_ms.is_nan() || event.wall_ms <= self.threshold_ms {
            return false;
        }
        event.top.sort_by(|a, b| b.wall_ms.total_cmp(&a.wall_ms));
        event.top.truncate(SLOW_TOP_SPANS);
        if self.events.len() == SLOW_RING_CAPACITY {
            self.events.pop_front();
        }
        self.events.push_back(event);
        true
    }

    pub fn records(&self) -> impl Iterator<Item = &SlowRecord> {
        self.events.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_fast_events_and_truncates_top_spans() {
        let mut ring = SlowRing::new(5.0);
        assert!(!ring.offer(SlowRecord {
            label: "fast".into(),
            t_secs: 0.1,
            counter: 1,
            wall_ms: 2.0,
            cpu_ms: None,
            top: vec![],
        }));
        let spans = (0..12)
            .map(|i| SlowSpan {
                name: format!("s{i}"),
                wall_ms: i as f32,
                cpu_ms: None,
                depth: 0,
            })
            .collect();
        assert!(ring.offer(SlowRecord {
            label: "slow".into(),
            t_secs: 0.2,
            counter: 2,
            wall_ms: 15.0,
            cpu_ms: Some(12.0),
            top: spans,
        }));
        assert_eq!(ring.len(), 1);
        let rec = ring.records().next().expect("record");
        assert_eq!(rec.top.len(), SLOW_TOP_SPANS);
        assert_eq!(rec.top[0].wall_ms, 11.0);
    }
}
