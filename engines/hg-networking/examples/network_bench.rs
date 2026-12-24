//! Reproducible Phase 9 HG Networking Engine benchmark (1 warmup + 5 measured runs).

use std::hint::black_box;
use std::time::{Duration, Instant};

use hg_networking::{
    AckTracker, AuthorityRole, DeliveryMode, DeltaCodec, DuplicateWindow, EntitySnapshot,
    FaultConfig, MemoryLoopbackTransport, MessageType, NetEntityId, Packet, SnapshotBuffer,
    SnapshotDeltaCodec, TransformSnapshot, PROTOCOL_VERSION,
};

fn stats(mut samples: Vec<f64>) -> (f64, f64, f64) {
    samples.sort_by(|a, b| a.total_cmp(b));
    let min = samples[0];
    let med = samples[samples.len() / 2];
    let max = samples[samples.len() - 1];
    (min, med, max)
}

fn main() {
    const N: usize = 50_000;
    const RUNS: usize = 5;
    let payload = vec![0xABu8; 64];

    let mut enc_ms = Vec::with_capacity(RUNS);
    let mut dec_ms = Vec::with_capacity(RUNS);
    let mut dup_ms = Vec::with_capacity(RUNS);
    let mut ack_ms = Vec::with_capacity(RUNS);
    let mut sync_ms = Vec::with_capacity(RUNS);
    let mut loop_ms = Vec::with_capacity(RUNS);

    for run in 0..=RUNS {
        let pkt = Packet::new(
            PROTOCOL_VERSION,
            DeliveryMode::Unreliable,
            MessageType::Snapshot,
            1,
            payload.clone(),
        );

        let t0 = Instant::now();
        let mut encoded = Vec::new();
        for _ in 0..N {
            encoded = pkt.encode(1024).unwrap();
            black_box(&encoded);
        }
        let e_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = Instant::now();
        for _ in 0..N {
            let d = Packet::decode(&encoded, PROTOCOL_VERSION, 1024).unwrap();
            black_box(d);
        }
        let d_ms = t1.elapsed().as_secs_f64() * 1000.0;

        let t2 = Instant::now();
        let mut win = DuplicateWindow::new(256);
        for i in 0..N as u32 {
            black_box(win.accept(i));
        }
        let w_ms = t2.elapsed().as_secs_f64() * 1000.0;

        let t3 = Instant::now();
        let mut tracker = AckTracker::new(256);
        let base = Instant::now();
        for i in 0..N as u32 {
            let seq = tracker.next_outgoing(base);
            tracker.record_received(i);
            tracker.process_ack(seq, 0, base + Duration::from_millis(4));
        }
        let a_ms = t3.elapsed().as_secs_f64() * 1000.0;

        let t4 = Instant::now();
        let codec = SnapshotDeltaCodec;
        let mut buf = SnapshotBuffer::new(16);
        let s_base = EntitySnapshot {
            tick: 1,
            net_id: NetEntityId(1),
            authority: AuthorityRole::ServerAuthoritative,
            transform: TransformSnapshot {
                position: [0.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        };
        for i in 2..=(N as u64) {
            let s_next = EntitySnapshot {
                tick: i,
                net_id: NetEntityId(1),
                authority: AuthorityRole::ServerAuthoritative,
                transform: TransformSnapshot {
                    position: [i as f64, 0.5, i as f64 * 0.25],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                },
            };
            let delta = codec.encode_delta(&s_base, &s_next).unwrap();
            let rebuilt = codec.apply_delta(&s_base, &delta).unwrap();
            buf.push(rebuilt);
            black_box(buf.sample(i as f64 - 0.5));
        }
        let sy_ms = t4.elapsed().as_secs_f64() * 1000.0;

        let t5 = Instant::now();
        let mut lb = MemoryLoopbackTransport::new(FaultConfig {
            drop_rate: 0.05,
            duplicate_rate: 0.05,
            reorder_rate: 0.10,
            seed: 1337,
            queue_capacity: 512,
        });
        for _ in 0..N {
            let _ = lb.send_bytes(encoded.clone(), 1024);
            if lb.queued() > 64 {
                black_box(lb.recv_bytes());
            }
        }
        while let Some(frame) = lb.recv_bytes() {
            black_box(frame);
        }
        let l_ms = t5.elapsed().as_secs_f64() * 1000.0;

        if run > 0 {
            enc_ms.push(e_ms);
            dec_ms.push(d_ms);
            dup_ms.push(w_ms);
            ack_ms.push(a_ms);
            sync_ms.push(sy_ms);
            loop_ms.push(l_ms);
        }
    }

    let print_row = |label: &str, v: Vec<f64>| {
        let (mn, md, mx) = stats(v);
        println!("{label:<26} min {mn:>6.3} / med {md:>6.3} / max {mx:>6.3} ms ({N} ops)");
    };
    println!("HG Networking Engine Benchmark (1 warmup + {RUNS} measured runs, 64B payload)");
    print_row("packet encode:", enc_ms);
    print_row("packet decode:", dec_ms);
    print_row("duplicate window:", dup_ms);
    print_row("ack tracker + RTT:", ack_ms);
    print_row("delta + interp:", sync_ms);
    print_row("fault loopback:", loop_ms);
}
