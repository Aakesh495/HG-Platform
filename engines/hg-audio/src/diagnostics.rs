//! Structured diagnostics snapshot for the HG Audio Engine.

use serde::{Deserialize, Serialize};

use crate::config::{AudioFormat, AudioLifecycleState};
use crate::device::DeviceStatus;

/// Serializable diagnostics snapshot covering voices, device status, queue depth, and timings.
///
/// Contains only bounded counts and timings — never private filesystem paths or sensitive data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDiagnosticsSnapshot {
    /// Current runtime lifecycle state.
    pub state: AudioLifecycleState,
    /// Active backend name (e.g., `"null"`, `"cpal"`).
    pub backend: String,
    /// Current output device status.
    pub device_status: DeviceStatus,
    /// Negotiated output sample rate and channel count.
    pub format: AudioFormat,
    /// Output callback buffer size in frames.
    pub buffer_frames: usize,
    /// Active playing voices reported by the audio callback.
    pub active_voices: u64,
    /// Game-thread reserved voice slots.
    pub reserved_voices: usize,
    /// Commands currently queued in the Game → Audio SPSC ring.
    pub queued_commands: usize,
    /// Command ring capacity.
    pub command_queue_capacity: usize,
    /// Cumulative dropped commands due to full queue.
    pub dropped_commands: u64,
    /// Cumulative dropped callback events.
    pub dropped_events: u64,
    /// Cumulative output underruns observed.
    pub underrun_count: u64,
    /// Last callback duration in microseconds.
    pub last_callback_us: u64,
    /// Last mixer processing duration in microseconds.
    pub last_mixer_us: u64,
}
