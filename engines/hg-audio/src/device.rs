//! Audio device enumeration, backend abstraction, `NullAudioBackend`, and recovery state.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::config::AudioFormat;
use crate::error::{AudioError, AudioResult};
use crate::queue::AudioSharedFlags;

/// Metadata describing an available audio output device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceInfo {
    /// Human-readable device name.
    pub name: String,
    /// True when this is the OS default output endpoint.
    pub is_default: bool,
    /// Default negotiated output format.
    pub default_format: AudioFormat,
}

/// Device status reported inside [`crate::diagnostics::AudioDiagnosticsSnapshot`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceStatus {
    /// Output device is open and active.
    Connected,
    /// Device disconnected; awaiting recovery rebuild on owner thread.
    Disconnected,
    /// No output device available (running silent fallback).
    #[default]
    Unavailable,
}

/// Backend-agnostic audio output interface.
///
/// Note: Real platform streams (such as `cpal::Stream` on Windows WASAPI) are `!Send` and
/// must be dropped and rebuilt on the exact thread that created them when
/// [`AudioSharedFlags::device_disconnected`] is signaled.
pub trait AudioBackend {
    /// Stable backend name (e.g., `"null"`, `"cpal-wasapi"`).
    fn name(&self) -> &'static str;
    /// Enumerates available output devices.
    fn enumerate_outputs(&self) -> AudioResult<Vec<AudioDeviceInfo>>;
    /// Opens or re-opens the output device using `format`.
    fn open_default(
        &mut self,
        format: AudioFormat,
        flags: Arc<AudioSharedFlags>,
    ) -> AudioResult<()>;
    /// Current device connection status.
    fn status(&self) -> DeviceStatus;
    /// Simulates or handles a disconnect event so owner thread can recover cleanly.
    fn recover(&mut self, format: AudioFormat, flags: Arc<AudioSharedFlags>) -> AudioResult<()>;
    /// Closes the output stream cleanly.
    fn close(&mut self);
}

/// Deterministic software/null audio backend usable on headless CI runners without speakers.
#[derive(Debug, Default)]
pub struct NullAudioBackend {
    status: DeviceStatus,
    recover_count: u64,
    fail_next_open: bool,
}

impl NullAudioBackend {
    /// Creates a new null audio backend.
    pub fn new() -> Self {
        Self {
            status: DeviceStatus::Unavailable,
            recover_count: 0,
            fail_next_open: false,
        }
    }

    /// Configures the next `open_default` / `recover` call to fail (for recovery testing).
    pub fn set_fail_next_open(&mut self, fail: bool) {
        self.fail_next_open = fail;
    }

    /// Number of successful recoveries executed.
    pub const fn recover_count(&self) -> u64 {
        self.recover_count
    }

    /// Simulates an OS device disconnect by flagging shared atomic state.
    pub fn simulate_disconnect(&mut self, flags: &AudioSharedFlags) {
        self.status = DeviceStatus::Disconnected;
        flags.device_disconnected.store(true, Ordering::Release);
    }
}

impl AudioBackend for NullAudioBackend {
    fn name(&self) -> &'static str {
        "null"
    }

    fn enumerate_outputs(&self) -> AudioResult<Vec<AudioDeviceInfo>> {
        Ok(vec![AudioDeviceInfo {
            name: "HG Null Output (Headless)".to_owned(),
            is_default: true,
            default_format: AudioFormat::default(),
        }])
    }

    fn open_default(
        &mut self,
        format: AudioFormat,
        _flags: Arc<AudioSharedFlags>,
    ) -> AudioResult<()> {
        format.validate()?;
        if self.fail_next_open {
            self.fail_next_open = false;
            self.status = DeviceStatus::Unavailable;
            return Err(AudioError::Device(
                "simulated output open failure".to_owned(),
            ));
        }
        self.status = DeviceStatus::Connected;
        Ok(())
    }

    fn status(&self) -> DeviceStatus {
        self.status
    }

    fn recover(&mut self, format: AudioFormat, flags: Arc<AudioSharedFlags>) -> AudioResult<()> {
        self.open_default(format, Arc::clone(&flags))?;
        flags.device_disconnected.store(false, Ordering::Release);
        self.recover_count = self.recover_count.saturating_add(1);
        Ok(())
    }

    fn close(&mut self) {
        self.status = DeviceStatus::Unavailable;
    }
}

/// Optional real OS output backend via `cpal` (Windows WASAPI / macOS CoreAudio / Linux ALSA).
/// Enabled with `--features cpal-backend`.
#[cfg(feature = "cpal-backend")]
pub mod cpal_backend {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    use super::*;

    /// Real OS audio output wrapper holding a `!Send` [`cpal::Stream`] on its owner thread.
    pub struct CpalAudioBackend {
        stream: Option<cpal::Stream>,
        status: DeviceStatus,
    }

    impl Default for CpalAudioBackend {
        fn default() -> Self {
            Self::new()
        }
    }

    impl CpalAudioBackend {
        /// Creates an unopened CPAL output backend.
        pub fn new() -> Self {
            Self {
                stream: None,
                status: DeviceStatus::Unavailable,
            }
        }
    }

    impl AudioBackend for CpalAudioBackend {
        fn name(&self) -> &'static str {
            "cpal"
        }

        fn enumerate_outputs(&self) -> AudioResult<Vec<AudioDeviceInfo>> {
            let host = cpal::default_host();
            let default_name = host
                .default_output_device()
                .and_then(|d| d.description().ok().map(|desc| desc.name().to_owned()));
            let devices = host
                .output_devices()
                .map_err(|e| AudioError::Device(e.to_string()))?;
            let mut out = Vec::new();
            for dev in devices {
                let name = dev
                    .description()
                    .ok()
                    .map(|d| d.name().to_owned())
                    .unwrap_or_else(|| "Unknown Device".to_owned());
                let default_format = dev
                    .default_output_config()
                    .map(|c| AudioFormat {
                        sample_rate: c.sample_rate(),
                        channels: c.channels(),
                    })
                    .unwrap_or_default();
                let is_default = default_name.as_deref() == Some(name.as_str());
                out.push(AudioDeviceInfo {
                    name,
                    is_default,
                    default_format,
                });
            }
            Ok(out)
        }

        fn open_default(
            &mut self,
            _format: AudioFormat,
            flags: Arc<AudioSharedFlags>,
        ) -> AudioResult<()> {
            let host = cpal::default_host();
            let device = host
                .default_output_device()
                .ok_or_else(|| AudioError::Device("no default output device found".to_owned()))?;
            let config: cpal::StreamConfig = device
                .default_output_config()
                .map_err(|e| AudioError::Device(e.to_string()))?
                .into();
            let err_flags = Arc::clone(&flags);
            let stream = device
                .build_output_stream(
                    &config,
                    move |data: &mut [f32], _| {
                        for sample in data.iter_mut() {
                            *sample = 0.0;
                        }
                    },
                    move |_err| {
                        // Signal owner thread to drop and rebuild the !Send stream safely.
                        err_flags.device_disconnected.store(true, Ordering::Release);
                    },
                    None,
                )
                .map_err(|e| AudioError::Device(e.to_string()))?;
            stream
                .play()
                .map_err(|e| AudioError::Device(e.to_string()))?;
            self.stream = Some(stream);
            self.status = DeviceStatus::Connected;
            Ok(())
        }

        fn status(&self) -> DeviceStatus {
            self.status
        }

        fn recover(
            &mut self,
            format: AudioFormat,
            flags: Arc<AudioSharedFlags>,
        ) -> AudioResult<()> {
            self.stream = None; // drop invalidated stream on owner thread
            self.status = DeviceStatus::Disconnected;
            self.open_default(format, Arc::clone(&flags))?;
            flags.device_disconnected.store(false, Ordering::Release);
            Ok(())
        }

        fn close(&mut self) {
            self.stream = None;
            self.status = DeviceStatus::Unavailable;
        }
    }
}
