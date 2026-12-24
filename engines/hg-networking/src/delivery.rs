//! Delivery semantics, duplicate detection window, ACK bitfield, and retry policy.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{NetworkError, NetworkResult};

/// Delivery guarantees requested per message.
///
/// Transport adapters map these onto native guarantees (e.g., TCP/QUIC reliable streams vs
/// UDP/QUIC unreliable datagrams) without duplicating congestion control unnecessarily.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum DeliveryMode {
    /// Delivered exactly once and in send order.
    ReliableOrdered = 0,
    /// Delivered exactly once; order may differ.
    ReliableUnordered = 1,
    /// Best-effort single-shot datagram; may drop or reorder.
    Unreliable = 2,
}

impl DeliveryMode {
    /// Parses a wire `u8` tag into a [`DeliveryMode`].
    pub fn from_wire(raw: u8) -> NetworkResult<Self> {
        match raw {
            0 => Ok(Self::ReliableOrdered),
            1 => Ok(Self::ReliableUnordered),
            2 => Ok(Self::Unreliable),
            other => Err(NetworkError::MalformedPacket(format!(
                "unknown delivery mode tag {other}"
            ))),
        }
    }
}

/// Bounded sliding window detecting duplicate and excessively stale sequence numbers.
#[derive(Debug, Clone)]
pub struct DuplicateWindow {
    initialized: bool,
    highest: u32,
    window_size: usize,
    seen: Vec<bool>,
    duplicates: u64,
}

impl DuplicateWindow {
    /// Creates a new window covering `window_size` sequence slots.
    pub fn new(window_size: usize) -> Self {
        let cap = window_size.clamp(32, 1024);
        Self {
            initialized: false,
            highest: 0,
            window_size: cap,
            seen: vec![false; cap],
            duplicates: 0,
        }
    }

    /// Returns `true` if `seq` is new and records it; returns `false` if duplicate or too old.
    pub fn accept(&mut self, seq: u32) -> bool {
        if !self.initialized {
            self.initialized = true;
            self.highest = seq;
            self.seen.fill(false);
            self.seen[(seq as usize) % self.window_size] = true;
            return true;
        }
        // Modular wrap-safe signed delta relative to `highest`.
        let diff = seq.wrapping_sub(self.highest) as i32;
        if diff == 0 {
            self.duplicates = self.duplicates.saturating_add(1);
            return false;
        }
        if diff > 0 {
            let advance = diff as usize;
            if advance >= self.window_size {
                self.seen.fill(false);
            } else {
                for step in 1..=advance {
                    let s = self.highest.wrapping_add(step as u32);
                    self.seen[(s as usize) % self.window_size] = false;
                }
            }
            self.highest = seq;
            self.seen[(seq as usize) % self.window_size] = true;
            return true;
        }
        let age = diff.unsigned_abs() as usize;
        if age >= self.window_size {
            self.duplicates = self.duplicates.saturating_add(1);
            return false;
        }
        let slot = (seq as usize) % self.window_size;
        if self.seen[slot] {
            self.duplicates = self.duplicates.saturating_add(1);
            return false;
        }
        self.seen[slot] = true;
        true
    }

    /// Total duplicate or out-of-window sequence numbers rejected.
    pub const fn duplicate_count(&self) -> u64 {
        self.duplicates
    }

    /// Highest accepted sequence number, if any packet has arrived.
    pub const fn highest_seq(&self) -> Option<u32> {
        if self.initialized {
            Some(self.highest)
        } else {
            None
        }
    }
}

/// Compact 32-bit ACK bitfield tracker with EWMA RTT estimation and bounded in-flight table.
#[derive(Debug)]
pub struct AckTracker {
    next_seq: u32,
    in_flight: HashMap<u32, Instant>,
    max_in_flight: usize,
    remote_ack: u32,
    remote_initialized: bool,
    remote_window: u32,
    rtt_ms_ewma: f64,
    sent_count: u64,
    acked_count: u64,
    lost_count: u64,
}

impl AckTracker {
    /// Creates a new tracker with bounded `max_in_flight` sequence history.
    pub fn new(max_in_flight: usize) -> Self {
        Self {
            next_seq: 1,
            in_flight: HashMap::new(),
            max_in_flight: max_in_flight.clamp(32, 4096),
            remote_ack: 0,
            remote_initialized: false,
            remote_window: 0,
            rtt_ms_ewma: 0.0,
            sent_count: 0,
            acked_count: 0,
            lost_count: 0,
        }
    }

    /// Allocates the next outgoing sequence number and records its send timestamp.
    pub fn next_outgoing(&mut self, now: Instant) -> u32 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        if self.in_flight.len() >= self.max_in_flight {
            // Evict oldest sequence to keep memory strictly bounded.
            if let Some(oldest) = self
                .in_flight
                .iter()
                .min_by_key(|(_, ts)| *ts)
                .map(|(k, _)| *k)
            {
                self.in_flight.remove(&oldest);
                self.lost_count = self.lost_count.saturating_add(1);
            }
        }
        self.in_flight.insert(seq, now);
        self.sent_count = self.sent_count.saturating_add(1);
        seq
    }

    /// Records receipt of a remote `seq`, updating the outgoing `(ack, ack_bits)` snapshot.
    pub fn record_received(&mut self, seq: u32) {
        if !self.remote_initialized {
            self.remote_initialized = true;
            self.remote_ack = seq;
            self.remote_window = 0;
            return;
        }
        let diff = seq.wrapping_sub(self.remote_ack) as i32;
        if diff > 0 {
            let shift = diff as u32;
            if shift < 32 {
                self.remote_window = (self.remote_window << shift) | (1u32 << (shift - 1));
            } else {
                self.remote_window = 0;
            }
            self.remote_ack = seq;
        } else if diff < 0 {
            let age = diff.unsigned_abs();
            if (1..=32).contains(&age) {
                self.remote_window |= 1u32 << (age - 1);
            }
        }
    }

    /// Returns `(ack, ack_bits)` to stamp onto outgoing headers.
    pub const fn current_ack_pair(&self) -> (u32, u32) {
        (self.remote_ack, self.remote_window)
    }

    /// Processes a remote `(ack, ack_bits)` pair, updating EWMA RTT and acknowledged counts.
    pub fn process_ack(&mut self, ack: u32, ack_bits: u32, now: Instant) {
        if ack == 0 {
            return;
        }
        self.ack_single(ack, now);
        for bit in 0..32u32 {
            if (ack_bits & (1u32 << bit)) != 0 {
                let s = ack.wrapping_sub(1 + bit);
                self.ack_single(s, now);
            }
        }
    }

    fn ack_single(&mut self, seq: u32, now: Instant) {
        if let Some(sent_at) = self.in_flight.remove(&seq) {
            let sample_ms = now.saturating_duration_since(sent_at).as_secs_f64() * 1000.0;
            if self.acked_count == 0 {
                self.rtt_ms_ewma = sample_ms;
            } else {
                self.rtt_ms_ewma = 0.875 * self.rtt_ms_ewma + 0.125 * sample_ms;
            }
            self.acked_count = self.acked_count.saturating_add(1);
        }
    }

    /// Expires unacknowledged entries older than `max_age`, counting them as lost.
    pub fn sweep_expired(&mut self, now: Instant, max_age: Duration) -> usize {
        let mut expired = 0usize;
        self.in_flight.retain(|_, sent_at| {
            let keep = now.saturating_duration_since(*sent_at) <= max_age;
            if !keep {
                expired += 1;
            }
            keep
        });
        self.lost_count = self.lost_count.saturating_add(expired as u64);
        expired
    }

    /// Current smoothed round-trip time estimate in milliseconds.
    pub const fn rtt_ms(&self) -> f64 {
        self.rtt_ms_ewma
    }

    /// Estimated packet loss ratio in `[0.0, 1.0]`.
    pub fn packet_loss_ratio(&self) -> f64 {
        let completed = self.acked_count.saturating_add(self.lost_count);
        if completed == 0 {
            0.0
        } else {
            self.lost_count as f64 / completed as f64
        }
    }
}

/// Bounded retry/backoff policy for connection attempts or control messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryPolicy {
    /// Maximum retry attempts before giving up.
    pub max_attempts: u32,
    /// Initial backoff delay.
    pub initial_delay: Duration,
    /// Maximum capped backoff delay.
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 4,
            initial_delay: Duration::from_millis(200),
            max_delay: Duration::from_secs(5),
        }
    }
}

impl RetryPolicy {
    /// Computes the exponential backoff delay for 0-based `attempt`, or `None` when exhausted.
    pub fn next_delay(&self, attempt: u32) -> Option<Duration> {
        if attempt >= self.max_attempts {
            return None;
        }
        let factor = 1u32.checked_shl(attempt.min(16)).unwrap_or(u32::MAX);
        let delay = self.initial_delay.saturating_mul(factor);
        Some(delay.min(self.max_delay))
    }
}
