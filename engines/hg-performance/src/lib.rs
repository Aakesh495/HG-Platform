//! Performance telemetry primitives for HG Native Runtime.
//!
//! Adapted from `horizon-perf-format` (`crates/horizon-perf-format/src/{counters,slow,timing}.rs`)
//! at upstream commit `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711`.
//! License: GNU LGPL-3.0-or-later. Original copyrights retained by upstream contributors.
//!
//! HG adaptations:
//! - Removed `prost`, `prost-build`, `protox`, and `flate2` build-time protobuf codegen.
//! - Added `serde::Serialize` / `serde::Deserialize` for direct IPC JSON transport.
//! - Retained exact tail-mean timing math, atomic counter/gauge registry, and slow-event ring.

pub mod counters;
pub mod slow;
pub mod timing;

pub use counters::{
    counter, gauge, global as counter_registry, Counter, CounterKind, CounterSnapshot, Gauge,
    Registry,
};
pub use slow::{SlowRecord, SlowRing, SlowSpan, SLOW_RING_CAPACITY, SLOW_TOP_SPANS};
pub use timing::{TimingRecorder, TimingSummary};
