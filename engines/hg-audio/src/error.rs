//! Structured error types for the HG Audio Engine.

use thiserror::Error;

use crate::voice::VoiceHandle;

/// Result alias for HG Audio Engine operations.
pub type AudioResult<T> = Result<T, AudioError>;

/// Structured errors returned by HG Audio Engine APIs.
#[derive(Debug, Error, PartialEq)]
pub enum AudioError {
    /// Invalid engine, mixer, DSP, or spatial configuration parameter.
    #[error("Invalid audio configuration for '{field}': {message}")]
    InvalidConfig {
        /// Parameter name.
        field: &'static str,
        /// Validation failure detail.
        message: String,
    },

    /// Operation is not permitted in the engine's current lifecycle state.
    #[error("Audio engine is in state '{0}'; operation is not permitted")]
    InvalidLifecycleState(&'static str),

    /// Output audio device could not be found, opened, or disconnected mid-stream.
    #[error("Audio device error: {0}")]
    Device(String),

    /// Bounded lock-free command or event queue is full.
    #[error("Audio {queue} queue is full (capacity {capacity})")]
    QueueFull {
        /// Queue identifier (`command`, `event`, `reclaim`, `stream`).
        queue: &'static str,
        /// Configured fixed capacity.
        capacity: usize,
    },

    /// Fixed voice pool is exhausted and no stealable voice is available.
    #[error("Audio voice pool exhausted (max voices: {0})")]
    NoFreeVoice(usize),

    /// Handle failed slot or generation validation.
    #[error("Stale or invalid voice handle {0:?}")]
    StaleVoice(VoiceHandle),

    /// Untrusted audio bytes failed format, header, or safety validation.
    #[error("Audio decode failed: {0}")]
    DecodeFailed(String),

    /// Underlying resource error propagated from `hg-resource`.
    #[error("Audio resource error: {0}")]
    Resource(String),

    /// Streaming I/O or buffer underflow/cancellation error.
    #[error("Audio stream error: {0}")]
    Stream(String),
}
