use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use hg_audio::{
    compute_spatial_mix, create_audio_queues, create_stream_ring, decode_wav, encode_wav_pcm16,
    AttenuationModel, AudioBackend, AudioBuffer, AudioCommand, AudioConfig,
    AudioDiagnosticsSnapshot, AudioEffect, AudioEngineSubsystem, AudioError, AudioEvent,
    AudioFormat, AudioLifecycleState, AudioMixer, BiquadFilter, BusId, DeviceStatus, FeedbackDelay,
    FilterMode, ListenerState, NullAudioBackend, OcclusionProvider, SimpleReverb, SpatialParams,
    WavResourceImporter, AUDIO_ENGINE_SUBSYSTEM_ID,
};
use hg_core::{Engine, EngineConfig};
use hg_physics::{
    ColliderDescriptor, PhysicsWorld, QueryFilter, Ray, RigidBodyDescriptor, Shape, Vec3,
};
use hg_resource::{ResourceKind, ResourceRegistry};

#[test]
fn config_and_wav_decoder_validate_untrusted_inputs() {
    assert!(matches!(
        AudioConfig {
            buffer_frames: 16,
            ..AudioConfig::default()
        }
        .validate(),
        Err(AudioError::InvalidConfig {
            field: "buffer_frames",
            ..
        })
    ));
    assert!(matches!(
        decode_wav(b"short"),
        Err(AudioError::DecodeFailed(_))
    ));
    assert!(matches!(
        decode_wav(&[0u8; 64]),
        Err(AudioError::DecodeFailed(_))
    ));

    // Valid WAV round-trip via encode_wav_pcm16 -> decode_wav.
    let fmt = AudioFormat {
        sample_rate: 48_000,
        channels: 2,
    };
    let tone = AudioBuffer::sine_wave(fmt, 440.0, 0.05, 0.5).unwrap();
    let wav = encode_wav_pcm16(&tone);
    let decoded = decode_wav(&wav).unwrap();
    assert_eq!(decoded.format, fmt);
    assert_eq!(decoded.frame_count(), tone.frame_count());
    assert!(decoded.samples.iter().all(|s| s.is_finite()));
}

#[test]
fn playback_mixer_buses_fades_soft_clip_reclaim_and_urgent_stop() {
    let cfg = AudioConfig {
        buffer_frames: 256,
        max_voices: 8,
        command_queue_capacity: 8,
        event_queue_capacity: 16,
        reclaim_queue_capacity: 16,
        ..AudioConfig::default()
    };
    let (mut game_q, audio_q) = create_audio_queues(
        cfg.command_queue_capacity,
        cfg.event_queue_capacity,
        cfg.reclaim_queue_capacity,
    );
    let mut mixer = AudioMixer::new(cfg, audio_q);
    let fmt = AudioFormat::default();
    let buf = Arc::new(AudioBuffer::sine_wave(fmt, 440.0, 0.01, 2.0).unwrap()); // loud -> tests soft_clip

    let handle = hg_audio::VoiceHandle {
        slot: 0,
        generation: std::num::NonZeroU32::MIN,
    };
    game_q
        .try_send(AudioCommand::Play {
            handle,
            buffer: Arc::clone(&buf),
            bus: BusId::Sfx,
            gain: 1.5,
            pan: 0.0,
            pitch: 1.0,
            looping: false,
            spatial: None,
        })
        .unwrap();

    let mut out = vec![0.0f32; 256 * 2];
    mixer.render_callback(&mut out);
    assert!(out.iter().any(|&s| s.abs() > 0.1));
    assert!(out.iter().all(|&s| s.is_finite() && s.abs() <= 1.0)); // soft-clipped safely

    // Run until voice finishes and check reclaim + completion event.
    for _ in 0..4 {
        mixer.render_callback(&mut out);
    }
    let mut events = Vec::new();
    game_q.drain_events(&mut events);
    assert!(events.contains(&AudioEvent::VoiceFinished(handle)));
    assert_eq!(game_q.reclaim_buffers(), 1);

    // Fill queue completely, verify overflow error, then verify urgent_stop_all still takes effect!
    let mut overflow = false;
    for _ in 0..16 {
        if game_q
            .try_send(AudioCommand::SetBusMute {
                bus: BusId::Ui,
                muted: false,
            })
            .is_err()
        {
            overflow = true;
            break;
        }
    }
    assert!(overflow);
    assert!(
        game_q
            .flags
            .dropped_commands
            .load(std::sync::atomic::Ordering::Relaxed)
            >= 1
    );
    game_q
        .flags
        .urgent_stop_all
        .store(true, std::sync::atomic::Ordering::Release);
    mixer.render_callback(&mut out);
    assert!(out.iter().all(|&s| s == 0.0));
}

#[test]
fn spatial_audio_attenuation_pan_doppler_and_physics_occlusion() {
    let listener = ListenerState::default();
    let near = SpatialParams {
        position: [1.0, 0.0, 0.0], // directly right
        attenuation: AttenuationModel::Inverse,
        ..SpatialParams::default()
    };
    let far = SpatialParams {
        position: [10.0, 0.0, 0.0],
        attenuation: AttenuationModel::Inverse,
        ..SpatialParams::default()
    };
    let m_near = compute_spatial_mix(&listener, &near);
    let m_far = compute_spatial_mix(&listener, &far);
    assert!(m_near.gain > m_far.gain);
    assert!(m_near.pan > 0.9); // panned right

    // Approaching source yields higher Doppler pitch than receding source.
    let approaching = SpatialParams {
        position: [0.0, 0.0, -10.0],
        velocity: [0.0, 0.0, 30.0],
        ..SpatialParams::default()
    };
    let receding = SpatialParams {
        position: [0.0, 0.0, -10.0],
        velocity: [0.0, 0.0, -30.0],
        ..SpatialParams::default()
    };
    assert!(compute_spatial_mix(&listener, &approaching).doppler_pitch > 1.0);
    assert!(compute_spatial_mix(&listener, &receding).doppler_pitch < 1.0);

    // Optional occlusion port backed by BVH-accelerated hg-physics raycast!
    struct PhysicsOcclusion(PhysicsWorld);
    impl OcclusionProvider for PhysicsOcclusion {
        fn occlusion_between(&mut self, l: [f64; 3], s: [f64; 3]) -> f32 {
            let lo = Vec3::new(l[0], l[1], l[2]);
            let so = Vec3::new(s[0], s[1], s[2]);
            let diff = so - lo;
            let dist = diff.length();
            let Ok(ray) = Ray::new(lo, diff) else {
                return 1.0;
            };
            match self.0.raycast(ray, dist, QueryFilter::default()) {
                Ok(Some(_)) => 0.25,
                _ => 1.0,
            }
        }
    }
    let mut pw = PhysicsWorld::new();
    pw.initialize().unwrap();
    let wall = pw
        .add_body(RigidBodyDescriptor::static_at(Vec3::new(0.0, 0.0, -5.0)))
        .unwrap();
    pw.add_collider(ColliderDescriptor::new(
        wall,
        Shape::Aabb {
            half_extents: Vec3::splat(2.0),
        },
    ))
    .unwrap();
    let mut occ = PhysicsOcclusion(pw);
    assert_eq!(
        occ.occlusion_between([0.0, 0.0, 0.0], [0.0, 0.0, -10.0]),
        0.25
    );
    assert_eq!(occ.occlusion_between([0.0, 0.0, 0.0], [0.0, 5.0, 0.0]), 1.0);
}

#[test]
fn dsp_effects_are_stable_and_streaming_enforces_backpressure_and_eof() {
    assert!(BiquadFilter::new(FilterMode::LowPass, -10.0, 0.7, 48_000).is_err());
    let mut lpf = BiquadFilter::new(FilterMode::LowPass, 1_000.0, 0.707, 48_000).unwrap();
    let mut delay = FeedbackDelay::new(64, 0.5, 0.4).unwrap();
    let mut reverb = SimpleReverb::new(48_000, 0.5, 0.3).unwrap();
    let mut buf = AudioBuffer::sine_wave(AudioFormat::default(), 440.0, 0.02, 0.5)
        .unwrap()
        .samples;
    buf[0] = f32::NAN; // verify NaN safety
    lpf.process(&mut buf);
    delay.process(&mut buf);
    reverb.process(&mut buf);
    assert!(buf.iter().all(|s| s.is_finite()));

    let (mut prod, mut cons) = create_stream_ring(512).unwrap();
    let raw_pcm = vec![0u8; 2048]; // 1024 i16 samples > 512 ring capacity
    let mut reader = Cursor::new(raw_pcm);
    let pushed = prod.refill_pcm16(&mut reader).unwrap();
    assert_eq!(pushed, 512);
    // Backpressure: ring full returns 0 pushed.
    assert_eq!(prod.refill_pcm16(&mut reader).unwrap(), 0);

    let mut out = vec![0.0f32; 512];
    let (got, underrun) = cons.read_samples(&mut out);
    assert_eq!(got, 512);
    assert!(!underrun);
    let _ = prod.refill_pcm16(&mut reader).unwrap();
    prod.cancel();
    assert!(prod.refill_pcm16(&mut reader).is_err());
}

#[test]
fn device_recovery_and_hg_core_resource_integration() {
    let mut backend = NullAudioBackend::new();
    let flags = hg_audio::AudioSharedFlags::new();
    assert_eq!(backend.enumerate_outputs().unwrap().len(), 1);
    backend
        .open_default(AudioFormat::default(), Arc::clone(&flags))
        .unwrap();
    assert_eq!(backend.status(), DeviceStatus::Connected);
    backend.simulate_disconnect(&flags);
    assert_eq!(backend.status(), DeviceStatus::Disconnected);
    backend
        .recover(AudioFormat::default(), Arc::clone(&flags))
        .unwrap();
    assert_eq!(backend.status(), DeviceStatus::Connected);
    assert_eq!(backend.recover_count(), 1);

    // Mount AudioEngineSubsystem inside hg_core::Engine and register WavResourceImporter in hg-resource.
    let mut res_reg = ResourceRegistry::new(None, 4 * 1024 * 1024).unwrap();
    res_reg.register_importer(Arc::new(WavResourceImporter::new(
        ResourceKind::SoundEffect,
    )));
    let id = res_reg
        .register_asset("sfx/beep.wav", ResourceKind::SoundEffect)
        .unwrap();
    let tone = AudioBuffer::sine_wave(AudioFormat::default(), 880.0, 0.02, 0.5).unwrap();
    let wav = encode_wav_pcm16(&tone);
    let h_wav = res_reg
        .load_from_bytes::<Arc<AudioBuffer>>(id, &wav, ResourceKind::SoundEffect, "sfx/beep.wav")
        .unwrap();
    let pcm_arc = Arc::clone(res_reg.get(h_wav).unwrap());

    let (mut asub, audio_q) = AudioEngineSubsystem::headless(AudioConfig::default()).unwrap();
    let mut mixer = AudioMixer::new(AudioConfig::default(), audio_q);
    let _vh = asub
        .play(pcm_arc, BusId::Sfx, 1.0, 0.0, 1.0, false, None)
        .unwrap();

    let mut engine = Engine::builder(EngineConfig::default())
        .unwrap()
        .register_subsystem(asub)
        .unwrap()
        .build()
        .unwrap();
    engine.initialize().unwrap();
    engine.start().unwrap();

    let mut out = vec![0.0f32; 512 * 2];
    mixer.render_callback(&mut out);
    let _ = engine.step_frame(Duration::from_millis(20)).unwrap();

    let snap = engine
        .subsystems()
        .get::<AudioEngineSubsystem>()
        .unwrap()
        .diagnostics_snapshot();
    let json = serde_json::to_string(&snap).unwrap();
    let rt: AudioDiagnosticsSnapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(rt.state, AudioLifecycleState::Running);
    assert_eq!(rt.backend, "null");

    let metrics = engine.diagnostics().registry().snapshot();
    assert!(metrics
        .iter()
        .any(|m| m.name == "hg.audio.last_callback_us"));
    assert!(engine.subsystems().get::<AudioEngineSubsystem>().is_some());
    let _ = AUDIO_ENGINE_SUBSYSTEM_ID;
    engine.shutdown().unwrap();
}
