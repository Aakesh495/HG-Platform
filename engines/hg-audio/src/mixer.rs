//! Real-time-safe 5-bus audio mixer executing inside the audio callback with zero allocations.

use std::sync::atomic::Ordering;
use std::time::Instant;

use crate::config::{AudioConfig, BusId};
use crate::dsp::{soft_clip, AudioEffect};
use crate::queue::{AudioCommand, AudioEvent, AudioQueueEnd};
use crate::spatial::{compute_spatial_mix, ListenerState};
use crate::voice::{VoiceSlot, VoiceState};

/// Per-bus mixing state (gain, mute, linear fade).
#[derive(Debug, Clone, Copy)]
pub struct BusState {
    /// Current linear gain.
    pub gain: f32,
    /// Muted flag.
    pub muted: bool,
    /// Fade target gain.
    fade_target: f32,
    /// Per-frame linear gain step toward `fade_target`.
    fade_step: f32,
    /// Remaining fade frames.
    fade_remaining: usize,
}

impl Default for BusState {
    fn default() -> Self {
        Self {
            gain: 1.0,
            muted: false,
            fade_target: 1.0,
            fade_step: 0.0,
            fade_remaining: 0,
        }
    }
}

/// Real-time-safe 5-bus audio mixer owning pre-allocated voice slots and scratch buffers.
pub struct AudioMixer {
    config: AudioConfig,
    voices: Vec<VoiceSlot>,
    buses: [BusState; BusId::COUNT],
    bus_effects: [Option<Box<dyn AudioEffect>>; BusId::COUNT],
    bus_scratch: [Vec<f32>; BusId::COUNT],
    listener: ListenerState,
    queues: AudioQueueEnd,
}

impl AudioMixer {
    /// Pre-allocates voices, bus buffers, and attaches the callback side of SPSC queues.
    pub fn new(config: AudioConfig, queues: AudioQueueEnd) -> Self {
        let cap = config.buffer_frames * 2;
        let voices = (0..config.max_voices).map(|_| VoiceSlot::idle()).collect();
        let bus_scratch = [
            vec![0.0; cap],
            vec![0.0; cap],
            vec![0.0; cap],
            vec![0.0; cap],
            vec![0.0; cap],
        ];
        Self {
            config,
            voices,
            buses: [BusState::default(); BusId::COUNT],
            bus_effects: [None, None, None, None, None],
            bus_scratch,
            listener: ListenerState::default(),
            queues,
        }
    }

    /// Attaches a pre-allocated DSP effect onto a mixer bus before starting playback.
    pub fn set_bus_effect(&mut self, bus: BusId, effect: Option<Box<dyn AudioEffect>>) {
        self.bus_effects[bus.index()] = effect;
    }

    /// Real-time-safe pull callback filling interleaved stereo `output` (`frames * 2`).
    ///
    /// Guarantees:
    /// - Zero heap allocations.
    /// - Zero blocking mutexes.
    /// - Zero filesystem/network/logging calls.
    /// - Checks urgent atomic flags (`shutdown`, `stop_all`, `pause`) before normal commands.
    pub fn render_callback(&mut self, output: &mut [f32]) {
        let cb_start = Instant::now();
        output.fill(0.0);

        // 1. Check urgent flags first so critical stop/shutdown commands are never lost.
        if self.queues.flags.urgent_shutdown.load(Ordering::Acquire) {
            self.stop_all_voices();
            self.queues.flags.active_voices.store(0, Ordering::Relaxed);
            return;
        }
        if self
            .queues
            .flags
            .urgent_stop_all
            .swap(false, Ordering::AcqRel)
        {
            self.stop_all_voices();
        }

        // 2. Drain bounded command queue without blocking.
        while let Ok(cmd) = self.queues.cmd_rx.pop() {
            self.apply_command(cmd);
        }

        if self.queues.flags.urgent_pause.load(Ordering::Acquire) {
            return;
        }

        let frames = (output.len() / 2).min(self.config.buffer_frames);
        let sample_count = frames * 2;
        if sample_count == 0 {
            return;
        }

        let mix_start = Instant::now();
        for buf in &mut self.bus_scratch {
            buf[..sample_count].fill(0.0);
        }

        // 3. Mix active voices into sub-buses.
        let mut active_count = 0u64;
        let out_rate = self.config.format.sample_rate as f64;
        for slot_idx in 0..self.voices.len() {
            let Some(buf_ref) = self.voices[slot_idx].buffer.as_ref() else {
                continue;
            };
            if self.voices[slot_idx].state != VoiceState::Playing {
                continue;
            }
            active_count += 1;
            let src_frames = buf_ref.frame_count();
            if src_frames == 0 {
                continue;
            }
            let src_ch = buf_ref.format.channels as usize;
            let src_rate = buf_ref.format.sample_rate as f64;

            let (spatial_gain, spatial_pan, doppler_pitch) =
                if let Some(sp) = self.voices[slot_idx].spatial.as_ref() {
                    let sm = compute_spatial_mix(&self.listener, sp);
                    (sm.gain, sm.pan, sm.doppler_pitch)
                } else {
                    (1.0, self.voices[slot_idx].pan, 1.0)
                };

            let gain = self.voices[slot_idx].gain * spatial_gain;
            let pan = spatial_pan.clamp(-1.0, 1.0);
            let angle = (pan + 1.0) * 0.25 * std::f32::consts::PI;
            let gain_l = gain * angle.cos();
            let gain_r = gain * angle.sin();
            let step = (src_rate / out_rate)
                * (self.voices[slot_idx].pitch.max(0.05) as f64)
                * (doppler_pitch as f64);
            let looping = self.voices[slot_idx].looping;
            let bus_idx = self.voices[slot_idx].bus.index();
            let bus_buf = &mut self.bus_scratch[bus_idx];
            let mut pos = self.voices[slot_idx].playhead_frame;
            let mut finished = false;

            for f in 0..frames {
                let idx = pos as usize;
                if idx >= src_frames {
                    if looping {
                        pos %= src_frames as f64;
                    } else {
                        finished = true;
                        break;
                    }
                }
                let i0 = (pos as usize).min(src_frames - 1);
                let i1 = if i0 + 1 < src_frames {
                    i0 + 1
                } else if looping {
                    0
                } else {
                    i0
                };
                let frac = (pos - i0 as f64) as f32;

                let s0_l = buf_ref.samples[i0 * src_ch];
                let s1_l = buf_ref.samples[i1 * src_ch];
                let l = s0_l + (s1_l - s0_l) * frac;

                let (s0_r, s1_r) = if src_ch >= 2 {
                    (
                        buf_ref.samples[i0 * src_ch + 1],
                        buf_ref.samples[i1 * src_ch + 1],
                    )
                } else {
                    (s0_l, s1_l)
                };
                let r = s0_r + (s1_r - s0_r) * frac;

                bus_buf[f * 2] += l * gain_l;
                bus_buf[f * 2 + 1] += r * gain_r;
                pos += step;
            }

            self.voices[slot_idx].playhead_frame = pos;
            if finished {
                let handle = crate::voice::VoiceHandle {
                    slot: slot_idx as u32,
                    generation: self.voices[slot_idx].generation,
                };
                self.release_voice_slot(slot_idx);
                self.queues.emit_event(AudioEvent::VoiceFinished(handle));
            }
        }

        // 4. Advance bus fades, process per-bus DSP effects, sum sub-buses into Master.
        for b_idx in 1..BusId::COUNT {
            let slice = &mut self.bus_scratch[b_idx][..sample_count];
            if let Some(effect) = self.bus_effects[b_idx].as_mut() {
                effect.process(slice);
            }
            let bus = &mut self.buses[b_idx];
            if bus.muted {
                continue;
            }
            for f in 0..frames {
                let g = advance_bus_gain(bus);
                self.bus_scratch[0][f * 2] += self.bus_scratch[b_idx][f * 2] * g;
                self.bus_scratch[0][f * 2 + 1] += self.bus_scratch[b_idx][f * 2 + 1] * g;
            }
        }

        // 5. Master DSP, headroom, mute, and smooth soft-clip limiter.
        let master_slice = &mut self.bus_scratch[0][..sample_count];
        if let Some(effect) = self.bus_effects[0].as_mut() {
            effect.process(master_slice);
        }
        let master = &mut self.buses[0];
        let headroom = self.config.headroom_gain;
        if !master.muted {
            for f in 0..frames {
                let g = advance_bus_gain(master) * headroom;
                output[f * 2] = soft_clip(self.bus_scratch[0][f * 2] * g);
                output[f * 2 + 1] = soft_clip(self.bus_scratch[0][f * 2 + 1] * g);
            }
        }

        self.queues
            .flags
            .active_voices
            .store(active_count, Ordering::Relaxed);
        self.queues
            .flags
            .last_mixer_us
            .store(mix_start.elapsed().as_micros() as u64, Ordering::Relaxed);
        self.queues
            .flags
            .last_callback_us
            .store(cb_start.elapsed().as_micros() as u64, Ordering::Relaxed);
    }

    fn apply_command(&mut self, cmd: AudioCommand) {
        match cmd {
            AudioCommand::Play {
                handle,
                buffer,
                bus,
                gain,
                pan,
                pitch,
                looping,
                spatial,
            } => {
                let idx = handle.slot as usize;
                if idx >= self.voices.len() {
                    let _ = self.queues.try_reclaim(buffer);
                    return;
                }
                if let Some(old) = self.voices[idx].buffer.take() {
                    let _ = self.queues.try_reclaim(old);
                }
                let v = &mut self.voices[idx];
                v.generation = handle.generation;
                v.state = VoiceState::Playing;
                v.buffer = Some(buffer);
                v.playhead_frame = 0.0;
                v.bus = bus;
                v.gain = if gain.is_finite() { gain.max(0.0) } else { 0.0 };
                v.pan = if pan.is_finite() {
                    pan.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                v.pitch = if pitch.is_finite() {
                    pitch.clamp(0.05, 8.0)
                } else {
                    1.0
                };
                v.looping = looping;
                v.spatial = spatial;
            }
            AudioCommand::Pause(h) => {
                if let Some(v) = self.voice_mut(h) {
                    if v.state == VoiceState::Playing {
                        v.state = VoiceState::Paused;
                    }
                }
            }
            AudioCommand::Resume(h) => {
                if let Some(v) = self.voice_mut(h) {
                    if v.state == VoiceState::Paused {
                        v.state = VoiceState::Playing;
                    }
                }
            }
            AudioCommand::Stop(h) => {
                let idx = h.slot as usize;
                if self.voice_mut(h).is_some() {
                    self.release_voice_slot(idx);
                    self.queues.emit_event(AudioEvent::VoiceStopped(h));
                }
            }
            AudioCommand::SetVoiceGain { handle, gain } => {
                if let Some(v) = self.voice_mut(handle) {
                    if gain.is_finite() {
                        v.gain = gain.max(0.0);
                    }
                }
            }
            AudioCommand::SetVoicePan { handle, pan } => {
                if let Some(v) = self.voice_mut(handle) {
                    if pan.is_finite() {
                        v.pan = pan.clamp(-1.0, 1.0);
                    }
                }
            }
            AudioCommand::SetVoiceSpatial { handle, params } => {
                if let Some(v) = self.voice_mut(handle) {
                    v.spatial = Some(params);
                }
            }
            AudioCommand::SetListener(lis) => {
                self.listener = lis;
            }
            AudioCommand::SetBusGain { bus, gain } => {
                if gain.is_finite() {
                    let b = &mut self.buses[bus.index()];
                    b.gain = gain.max(0.0);
                    b.fade_remaining = 0;
                }
            }
            AudioCommand::SetBusMute { bus, muted } => {
                self.buses[bus.index()].muted = muted;
            }
            AudioCommand::StartBusFade {
                bus,
                target_gain,
                duration_secs,
            } => {
                if target_gain.is_finite() && duration_secs.is_finite() {
                    let b = &mut self.buses[bus.index()];
                    let target = target_gain.max(0.0);
                    let frames = (duration_secs.max(0.0) * self.config.format.sample_rate as f32)
                        .round() as usize;
                    if frames == 0 {
                        b.gain = target;
                        b.fade_remaining = 0;
                    } else {
                        b.fade_target = target;
                        b.fade_step = (target - b.gain) / frames as f32;
                        b.fade_remaining = frames;
                    }
                }
            }
        }
    }

    fn voice_mut(&mut self, h: crate::voice::VoiceHandle) -> Option<&mut VoiceSlot> {
        let v = self.voices.get_mut(h.slot as usize)?;
        if v.generation == h.generation && v.state != VoiceState::Idle {
            Some(v)
        } else {
            None
        }
    }

    fn release_voice_slot(&mut self, idx: usize) {
        let v = &mut self.voices[idx];
        v.state = VoiceState::Idle;
        v.playhead_frame = 0.0;
        if let Some(buf) = v.buffer.take() {
            let _ = self.queues.try_reclaim(buf);
        }
    }

    fn stop_all_voices(&mut self) {
        for idx in 0..self.voices.len() {
            if self.voices[idx].state != VoiceState::Idle {
                self.release_voice_slot(idx);
            }
        }
    }
}

#[inline]
fn advance_bus_gain(bus: &mut BusState) -> f32 {
    if bus.fade_remaining > 0 {
        bus.gain += bus.fade_step;
        bus.fade_remaining -= 1;
        if bus.fade_remaining == 0 {
            bus.gain = bus.fade_target;
        }
    }
    bus.gain
}
