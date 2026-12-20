//! Atomic counters and gauges adapted from `horizon-perf-format/src/counters.rs`
//! (commit `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711`, LGPL-3.0-or-later).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CounterKind {
    Sum,
    Gauge,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CounterSnapshot {
    pub name: String,
    pub labels: Vec<(String, String)>,
    pub unit: String,
    pub kind: CounterKind,
    pub value: f64,
}

/// A running total: registering the same name and labels returns a handle to the same total.
#[derive(Clone)]
pub struct Counter(Arc<AtomicU64>);

impl Counter {
    pub fn add(&self, n: u64) {
        self.0.fetch_add(n, Ordering::Relaxed);
    }

    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// The last value set.
#[derive(Clone)]
pub struct Gauge(Arc<AtomicU64>);

impl Gauge {
    pub fn set(&self, value: f64) {
        self.0.store(value.to_bits(), Ordering::Relaxed);
    }

    pub fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }
}

type Labels = Vec<(String, String)>;

struct Entry {
    name: String,
    labels: Labels,
    unit: String,
    kind: CounterKind,
    value: Arc<AtomicU64>,
}

#[derive(Default)]
struct Inner {
    entries: Vec<Entry>,
    index: HashMap<(String, Labels, u8), usize>,
}

/// Counters by name and labels; a name with other labels (or another kind) is a separate series.
#[derive(Default)]
pub struct Registry {
    inner: Mutex<Inner>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn counter(&self, name: &str, labels: &[(&str, &str)]) -> Counter {
        self.counter_with_unit(name, labels, "")
    }

    pub fn counter_with_unit(&self, name: &str, labels: &[(&str, &str)], unit: &str) -> Counter {
        Counter(self.register(name, labels, unit, CounterKind::Sum))
    }

    pub fn gauge(&self, name: &str, labels: &[(&str, &str)]) -> Gauge {
        self.gauge_with_unit(name, labels, "")
    }

    pub fn gauge_with_unit(&self, name: &str, labels: &[(&str, &str)], unit: &str) -> Gauge {
        Gauge(self.register(name, labels, unit, CounterKind::Gauge))
    }

    pub fn len(&self) -> usize {
        self.lock().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn snapshot(&self) -> Vec<CounterSnapshot> {
        let inner = self.lock();
        inner
            .entries
            .iter()
            .map(|e| {
                let raw = e.value.load(Ordering::Relaxed);
                let value = match e.kind {
                    CounterKind::Gauge => f64::from_bits(raw),
                    CounterKind::Sum => raw as f64,
                };
                CounterSnapshot {
                    name: e.name.clone(),
                    labels: e.labels.clone(),
                    unit: e.unit.clone(),
                    kind: e.kind,
                    value,
                }
            })
            .collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn register(
        &self,
        name: &str,
        labels: &[(&str, &str)],
        unit: &str,
        kind: CounterKind,
    ) -> Arc<AtomicU64> {
        let mut labels: Labels = labels
            .iter()
            .map(|&(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        labels.sort();
        let mut inner = self.lock();
        let key = (name.to_owned(), labels, kind as u8);
        if let Some(&i) = inner.index.get(&key) {
            return inner.entries[i].value.clone();
        }
        let value = Arc::new(AtomicU64::new(0));
        let i = inner.entries.len();
        inner.entries.push(Entry {
            name: key.0.clone(),
            labels: key.1.clone(),
            unit: unit.to_owned(),
            kind,
            value: value.clone(),
        });
        inner.index.insert(key, i);
        value
    }
}

pub fn global() -> &'static Registry {
    static GLOBAL: OnceLock<Registry> = OnceLock::new();
    GLOBAL.get_or_init(Registry::new)
}

pub fn counter(name: &str, labels: &[(&str, &str)]) -> Counter {
    global().counter(name, labels)
}

pub fn gauge(name: &str, labels: &[(&str, &str)]) -> Gauge {
    global().gauge(name, labels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuses_series_and_snapshots_values() {
        let reg = Registry::new();
        let c1 = reg.counter("ipc.requests", &[("cmd", "heartbeat")]);
        let c2 = reg.counter("ipc.requests", &[("cmd", "heartbeat")]);
        c1.add(3);
        c2.add(4);
        assert_eq!(c1.get(), 7);

        let g = reg.gauge_with_unit("ipc.last_ms", &[], "ms");
        g.set(1.25);
        assert_eq!(reg.len(), 2);

        let snap = reg.snapshot();
        assert_eq!(snap[0].value, 7.0);
        assert_eq!(snap[1].value, 1.25);
    }
}
