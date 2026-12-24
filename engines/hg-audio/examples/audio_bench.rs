//! Multi-iteration reproducible benchmark harness for HG Audio Engine.
//!
//! Run with: `cargo run -p hg-audio --release --example audio_bench`

use std::sync::Arc;
use std::time::Instant;

use hg_audio::{
    create_audio_queues, decode_wav, encode_wav_pcm16, AudioBuffer, AudioCommand, AudioConfig,
    AudioFormat, AudioMixer, BiquadFilter, BusId, FilterMode, SimpleReverb, SpatialParams,
    VoiceHandle,
};

fn stats(samples: &mut [f64]) -> (f64, f64, f64) {
    samples.sort_by(|a, b| a.total_cmp(b));
    (
        samples[0],
        samples[samples.len() / 2],
        samples[samples.len() - 1],
    )
}

fn bench_mix_voices(voice_count: usize, with_dsp: bool) -> f64 {
    let cfg = AudioConfig {
        max_voices: voice_count.max(64),
        buffer_frames: 512,
        ..AudioConfig::default()
    };
    let (mut game_q, audio_q) = create_audio_queues(256, 256, 256);
    let mut mixer = AudioMixer::new(cfg, audio_q);
    if with_dsp {
        mixer.set_bus_effect(
            BusId::Sfx,
            Some(Box::new(
                BiquadFilter::new(FilterMode::LowPass, 3_500.0, 0.707, 48_000).unwrap(),
            )),
        );
        mixer.set_bus_effect(
            BusId::Master,
            Some(Box::new(SimpleReverb::new(48_000, 0.45, 0.2).unwrap())),
        );
    }
    let buf = Arc::new(AudioBuffer::sine_wave(AudioFormat::default(), 440.0, 0.5, 0.2).unwrap());
    for i in 0..voice_count {
        game_q
            .try_send(AudioCommand::Play {
                handle: VoiceHandle {
                    slot: i as u32,
                    generation: std::num::NonZeroU32::MIN,
                },
                buffer: Arc::clone(&buf),
                bus: BusId::Sfx,
                gain: 0.25,
                pan: 0.0,
                pitch: 1.0,
                looping: true,
                spatial: Some(SpatialParams {
                    position: [(i as f64) * 0.5 - 5.0, 0.0, -3.0],
                    velocity: [1.0, 0.0, 0.0],
                    ..SpatialParams::default()
                }),
            })
            .unwrap();
    }

    let mut out = vec![0.0f32; 512 * 2];
    let t = Instant::now();
    const BLOCKS: usize = 100; // 1.067s of audio at 48kHz / 512 frames
    for _ in 0..BLOCKS {
        mixer.render_callback(&mut out);
    }
    (t.elapsed().as_secs_f64() * 1000.0) / BLOCKS as f64
}

fn main() {
    let tone = AudioBuffer::sine_wave(AudioFormat::default(), 440.0, 1.0, 0.5).unwrap();
    let wav = encode_wav_pcm16(&tone);
    let _ = bench_mix_voices(8, false); // warmup

    const RUNS: usize = 5;
    let mut v8 = Vec::with_capacity(RUNS);
    let mut v32 = Vec::with_capacity(RUNS);
    let mut v64 = Vec::with_capacity(RUNS);
    let mut v64_dsp = Vec::with_capacity(RUNS);
    let mut wav_ms = Vec::with_capacity(RUNS);

    for _ in 0..RUNS {
        v8.push(bench_mix_voices(8, false));
        v32.push(bench_mix_voices(32, false));
        v64.push(bench_mix_voices(64, false));
        v64_dsp.push(bench_mix_voices(64, true));
        let t = Instant::now();
        let _ = decode_wav(&wav).unwrap();
        wav_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    let (a0, a1, a2) = stats(&mut v8);
    let (b0, b1, b2) = stats(&mut v32);
    let (c0, c1, c2) = stats(&mut v64);
    let (d0, d1, d2) = stats(&mut v64_dsp);
    let (w0, w1, w2) = stats(&mut wav_ms);

    println!("=== HG Audio Engine Benchmark (48kHz stereo, 512 frames = 10.67ms deadline, {RUNS} runs + 1 warmup, release) ===");
    println!("mix 8 spatial voices:      min {a0:.3} / med {a1:.3} / max {a2:.3} ms/block");
    println!("mix 32 spatial voices:     min {b0:.3} / med {b1:.3} / max {b2:.3} ms/block");
    println!("mix 64 spatial voices:     min {c0:.3} / med {c1:.3} / max {c2:.3} ms/block");
    println!("mix 64 + LPF + Reverb:     min {d0:.3} / med {d1:.3} / max {d2:.3} ms/block");
    println!("decode 1s stereo WAV:      min {w0:.3} / med {w1:.3} / max {w2:.3} ms");
}
