use std::net::SocketAddr;
use std::time::{Duration, Instant};

use hg_core::{Engine, EngineConfig, SubsystemBudgetLimit};
use hg_entity::{EntityWorld, EntityWorldId};
use hg_networking::{
    connect_tcp, read_tcp_packet, sanitize_peer_text, write_tcp_packet, AckTracker, AssetSyncRef,
    Authenticator, AuthorityRole, ChunkSyncRef, ConnectionRegistry, ConnectionState, DeliveryMode,
    DeltaCodec, DuplicateWindow, EntityIdMap, EntitySnapshot, FaultConfig, HmacAuthenticator,
    MemoryLoopbackTransport, MessageType, NetEntityId, NetworkCommand, NetworkConfig, NetworkError,
    NetworkEvent, NetworkLifecycle, NetworkRuntime, NetworkState, NetworkTick,
    NetworkingEngineSubsystem, Packet, ReconnectPolicy, RetryPolicy, SnapshotBuffer,
    SnapshotDeltaCodec, TcpTransportListener, TransformSnapshot, UdpEndpoint,
    NETWORKING_ENGINE_SUBSYSTEM_ID, PACKET_HEADER_BYTES, PACKET_MAGIC, PROTOCOL_VERSION,
};
use hg_physics::{PhysicsTransform, Quat, Vec3};
use hg_resource::AssetId;
use hg_world::ChunkCoord;

#[test]
fn config_validation_and_lifecycle_transitions() {
    assert!(NetworkConfig::default().validate().is_ok());

    let bad_ver = NetworkConfig {
        protocol_version: 0,
        ..NetworkConfig::default()
    };
    assert!(bad_ver.validate().is_err());

    let bad_pkt = NetworkConfig {
        max_packet_bytes: 16,
        ..NetworkConfig::default()
    };
    assert!(bad_pkt.validate().is_err());

    let bad_conn = NetworkConfig {
        max_connections: 0,
        ..NetworkConfig::default()
    };
    assert!(bad_conn.validate().is_err());

    let bad_tick = NetworkConfig {
        tick_hz: 500,
        ..NetworkConfig::default()
    };
    assert!(bad_tick.validate().is_err());

    let bad_win = NetworkConfig {
        duplicate_window_size: 4,
        ..NetworkConfig::default()
    };
    assert!(bad_win.validate().is_err());

    let mut lc = NetworkLifecycle::new();
    assert_eq!(lc.state(), NetworkState::Uninitialized);
    assert!(lc.transition_to(NetworkState::Running).is_err());
    lc.transition_to(NetworkState::Initializing).unwrap();
    lc.transition_to(NetworkState::Running).unwrap();
    lc.transition_to(NetworkState::Draining).unwrap();
    lc.transition_to(NetworkState::Stopped).unwrap();
    // Restart permitted from Stopped
    lc.transition_to(NetworkState::Initializing).unwrap();
    assert_eq!(lc.transition_count(), 5);
}

#[test]
fn protocol_roundtrip_version_malformed_and_oversized_rejection() {
    let mut pkt = Packet::new(
        PROTOCOL_VERSION,
        DeliveryMode::ReliableOrdered,
        MessageType::Payload,
        42,
        b"hg-payload".to_vec(),
    );
    pkt.header.ack = 40;
    pkt.header.ack_bits = 0b1010;

    let encoded = pkt.encode(1024).unwrap();
    let decoded = Packet::decode(&encoded, PROTOCOL_VERSION, 1024).unwrap();
    assert_eq!(decoded, pkt);

    // Wrong version rejected
    assert!(matches!(
        Packet::decode(&encoded, PROTOCOL_VERSION + 1, 1024),
        Err(NetworkError::VersionMismatch { .. })
    ));

    // Corrupt magic rejected
    let mut bad_magic = encoded.clone();
    bad_magic[0] = b'X';
    assert!(matches!(
        Packet::decode(&bad_magic, PROTOCOL_VERSION, 1024),
        Err(NetworkError::MalformedPacket(_))
    ));

    // Unknown delivery / message tags rejected
    let mut bad_delivery = encoded.clone();
    bad_delivery[6] = 99;
    assert!(matches!(
        Packet::decode(&bad_delivery, PROTOCOL_VERSION, 1024),
        Err(NetworkError::MalformedPacket(_))
    ));
    let mut bad_msg = encoded.clone();
    bad_msg[7] = 250;
    assert!(matches!(
        Packet::decode(&bad_msg, PROTOCOL_VERSION, 1024),
        Err(NetworkError::MalformedPacket(_))
    ));

    // Trailing bytes rejected
    let mut trailing = encoded.clone();
    trailing.push(0);
    assert!(matches!(
        Packet::decode(&trailing, PROTOCOL_VERSION, 1024),
        Err(NetworkError::MalformedPacket(_))
    ));

    // Truncated header rejected
    assert!(matches!(
        Packet::decode(&encoded[..8], PROTOCOL_VERSION, 1024),
        Err(NetworkError::MalformedPacket(_))
    ));

    // Attacker-controlled oversized payload_len rejected strictly at header stage
    let mut evil_header = [0u8; PACKET_HEADER_BYTES];
    evil_header[0..4].copy_from_slice(&PACKET_MAGIC);
    evil_header[4..6].copy_from_slice(&PROTOCOL_VERSION.to_be_bytes());
    evil_header[6] = DeliveryMode::Unreliable as u8;
    evil_header[7] = MessageType::Payload as u8;
    evil_header[20..24].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(matches!(
        Packet::decode_header(&evil_header, PROTOCOL_VERSION, 4096),
        Err(NetworkError::PayloadTooLarge { .. })
    ));

    assert_eq!(sanitize_peer_text("ok\r\nforged\x00", 32), "okforged");
}

#[test]
fn duplicate_window_ack_tracker_retry_and_hmac_auth() {
    let mut win = DuplicateWindow::new(64);
    assert!(win.accept(1));
    assert!(!win.accept(1)); // duplicate
    assert!(win.accept(5));
    assert!(win.accept(3)); // out-of-order within window
    assert!(!win.accept(3)); // duplicate out-of-order
    assert!(win.accept(100));
    assert!(!win.accept(10)); // too old
    assert_eq!(win.duplicate_count(), 3);
    assert_eq!(win.highest_seq(), Some(100));

    // Wraparound safety near u32::MAX
    let mut wrap = DuplicateWindow::new(64);
    assert!(wrap.accept(u32::MAX - 2));
    assert!(wrap.accept(1));
    assert!(!wrap.accept(u32::MAX - 2));

    let t0 = Instant::now();
    let mut tracker = AckTracker::new(64);
    let s1 = tracker.next_outgoing(t0);
    let s2 = tracker.next_outgoing(t0);
    tracker.record_received(10);
    tracker.record_received(12);
    assert_eq!(tracker.current_ack_pair(), (12, 0b10));
    tracker.process_ack(s2, 0b1, t0 + Duration::from_millis(12));
    assert!(tracker.rtt_ms() >= 11.9);
    assert_eq!(s1, 1);
    assert_eq!(tracker.packet_loss_ratio(), 0.0);

    let s3 = tracker.next_outgoing(t0);
    assert_eq!(s3, 3);
    assert_eq!(
        tracker.sweep_expired(t0 + Duration::from_secs(10), Duration::from_secs(2)),
        1
    );
    assert!(tracker.packet_loss_ratio() > 0.0);

    let retry = RetryPolicy {
        max_attempts: 3,
        initial_delay: Duration::from_millis(100),
        max_delay: Duration::from_millis(250),
    };
    assert_eq!(retry.next_delay(0), Some(Duration::from_millis(100)));
    assert_eq!(retry.next_delay(1), Some(Duration::from_millis(200)));
    assert_eq!(retry.next_delay(2), Some(Duration::from_millis(250)));
    assert_eq!(retry.next_delay(3), None);
    assert!(ReconnectPolicy::default().enabled);

    // HMAC authenticator rejects short secrets and redacts Debug output
    assert!(HmacAuthenticator::new(b"short").is_err());
    let auth = HmacAuthenticator::new(b"0123456789abcdef0123456789abcdef").unwrap();
    let debug_str = format!("{auth:?}");
    assert!(!debug_str.contains("0123456789"));
    assert!(debug_str.contains("redacted"));
    let proof = auth.create_proof(b"nonce-42");
    assert!(auth.verify_proof(b"nonce-42", &proof).is_ok());
    assert!(auth.verify_proof(b"nonce-43", &proof).is_err());
}

#[test]
fn connection_registry_limits_and_timeout_sweep() {
    let mut reg = ConnectionRegistry::new(2, 64);
    let t0 = Instant::now();
    let c1 = reg.register("127.0.0.1:4001", t0).unwrap();
    let c2 = reg.register("127.0.0.1:4002", t0).unwrap();
    assert!(matches!(
        reg.register("127.0.0.1:4003", t0),
        Err(NetworkError::ConnectionLimitReached { limit: 2 })
    ));

    reg.set_state(c1, ConnectionState::Connected, t0 + Duration::from_secs(3))
        .unwrap();
    // Sweep at t0+6s: c2 still handshaking past 5s expires; c1 active within 30s stays.
    let expired = reg.sweep_timeouts(
        t0 + Duration::from_secs(6),
        Duration::from_secs(5),
        Duration::from_secs(30),
    );
    assert_eq!(expired, vec![c2]);
    assert_eq!(reg.len(), 1);
    assert!(reg.remove(c1).is_some());
    assert!(reg.is_empty());
}

#[test]
fn fault_injecting_loopback_simulates_loss_dup_and_reorder() {
    let mut net = MemoryLoopbackTransport::new(FaultConfig {
        drop_rate: 0.25,
        duplicate_rate: 0.30,
        reorder_rate: 0.40,
        seed: 42,
        queue_capacity: 512,
    });
    for seq in 0..200u32 {
        let pkt = Packet::new(
            PROTOCOL_VERSION,
            DeliveryMode::Unreliable,
            MessageType::Snapshot,
            seq,
            vec![seq as u8],
        );
        net.send_bytes(pkt.encode(256).unwrap(), 256).unwrap();
    }
    assert!(net.dropped_count() > 0);
    assert!(net.duplicated_count() > 0);
    assert!(net.reordered_count() > 0);

    let mut dup_win = DuplicateWindow::new(256);
    let mut unique = 0u64;
    while let Some(raw) = net.recv_bytes() {
        let pkt = Packet::decode(&raw, PROTOCOL_VERSION, 256).unwrap();
        if dup_win.accept(pkt.header.sequence) {
            unique += 1;
        }
    }
    assert!(unique > 0 && unique < 200);
}

#[tokio::test]
async fn tcp_and_udp_loopback_roundtrip_and_disconnect() {
    let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let listener = TcpTransportListener::bind(addr).await.unwrap();
    let bound = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let incoming = read_tcp_packet(&mut stream, PROTOCOL_VERSION, 4096, Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(incoming.payload, b"ping");
        let reply = Packet::new(
            PROTOCOL_VERSION,
            DeliveryMode::ReliableOrdered,
            MessageType::Heartbeat,
            incoming.header.sequence,
            b"pong".to_vec(),
        );
        write_tcp_packet(&mut stream, &reply, 4096, Duration::from_secs(2))
            .await
            .unwrap();
        // Second read after client drops yields Disconnected
        let res =
            read_tcp_packet(&mut stream, PROTOCOL_VERSION, 4096, Duration::from_secs(2)).await;
        assert!(matches!(res, Err(NetworkError::Disconnected)));
    });

    let mut client = connect_tcp(bound, Duration::from_secs(2)).await.unwrap();
    let ping = Packet::new(
        PROTOCOL_VERSION,
        DeliveryMode::ReliableOrdered,
        MessageType::Heartbeat,
        1,
        b"ping".to_vec(),
    );
    write_tcp_packet(&mut client, &ping, 4096, Duration::from_secs(2))
        .await
        .unwrap();
    let pong = read_tcp_packet(&mut client, PROTOCOL_VERSION, 4096, Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(pong.payload, b"pong");
    drop(client);
    server.await.unwrap();

    // UDP loopback
    let a = UdpEndpoint::bind(addr, PROTOCOL_VERSION, 2048)
        .await
        .unwrap();
    let mut b = UdpEndpoint::bind(addr, PROTOCOL_VERSION, 2048)
        .await
        .unwrap();
    let b_addr = b.local_addr().unwrap();
    let dgram = Packet::new(
        PROTOCOL_VERSION,
        DeliveryMode::Unreliable,
        MessageType::Input,
        7,
        b"udp-ok".to_vec(),
    );
    a.send_packet(&dgram, b_addr).await.unwrap();
    let (recv, from) = b.recv_packet(Duration::from_secs(2)).await.unwrap();
    assert_eq!(recv.payload, b"udp-ok");
    assert_eq!(from, a.local_addr().unwrap());
}

#[test]
fn sync_entity_map_deltas_interpolation_and_refs() {
    let mut world_a = EntityWorld::new();
    let world_b = EntityWorld::new();
    let e_a = world_a.create_entity().unwrap();
    let e_b = world_b.world_id();
    let foreign = hg_entity::EntityId::from_parts(e_b, 0, std::num::NonZeroU32::MIN);

    let mut map = EntityIdMap::new(world_a.world_id());
    let net_id = map.bind_auto(e_a).unwrap();
    assert_eq!(map.get_local(net_id), Some(e_a));
    assert_eq!(map.get_net(e_a), Some(net_id));
    // Reject cross-world handle
    assert!(map.bind_explicit(NetEntityId(99), foreign).is_err());
    assert!(EntityWorldId::from_raw(999) != world_a.world_id());

    let t1 = TransformSnapshot::from_physics(PhysicsTransform {
        position: Vec3::new(0.0, 1.0, 2.0),
        rotation: Quat {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        },
    });
    let t2 = TransformSnapshot {
        position: [10.0, 1.0, 6.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
    };
    let s1 = EntitySnapshot {
        tick: 1,
        net_id,
        authority: AuthorityRole::ServerAuthoritative,
        transform: t1,
    };
    let s2 = EntitySnapshot {
        tick: 3,
        net_id,
        authority: AuthorityRole::ServerAuthoritative,
        transform: t2,
    };
    let codec = SnapshotDeltaCodec;
    let delta = codec.encode_delta(&s1, &s2).unwrap();
    let rebuilt = codec.apply_delta(&s1, &delta).unwrap();
    assert_eq!(rebuilt, s2);

    // Non-finite rejected
    let nan_snap = TransformSnapshot {
        position: [f64::NAN, 0.0, 0.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
    };
    assert!(nan_snap.to_physics().is_err());

    let mut buf = SnapshotBuffer::new(4);
    buf.push(s1);
    buf.push(s2);
    let mid = buf.sample(2.0).unwrap();
    assert!((mid.position[0] - 5.0).abs() < 1e-9);
    assert!((mid.position[2] - 4.0).abs() < 1e-9);

    let chunk_ref = ChunkSyncRef {
        coord: ChunkCoord::new(-1, 4),
        revision: 3,
    };
    let asset_ref = AssetSyncRef {
        asset_id: AssetId::from_logical_key("textures/stone.png").unwrap(),
        version: 2,
    };
    assert_eq!(chunk_ref.coord.x, -1);
    assert_eq!(asset_ref.version, 2);

    let mut tick = NetworkTick::new(20);
    assert_eq!(tick.advance(Duration::from_millis(120)), 2);
    assert_eq!(tick.current_tick(), 2);
}

#[tokio::test]
async fn runtime_bounded_queues_and_graceful_shutdown() {
    let cfg = NetworkConfig {
        outbound_queue_capacity: 2,
        inbound_queue_capacity: 2,
        max_connections: 2,
        ..NetworkConfig::default()
    };
    let mut rt = NetworkRuntime::new(cfg).unwrap();
    rt.start().unwrap();
    let c1 = rt.register_peer("127.0.0.1:5000").unwrap();
    let pkt = Packet::new(
        PROTOCOL_VERSION,
        DeliveryMode::ReliableOrdered,
        MessageType::Payload,
        1,
        b"hi".to_vec(),
    );
    rt.try_send(NetworkCommand::SendPacket {
        conn: c1,
        packet: pkt.clone(),
    })
    .unwrap();
    rt.try_send(NetworkCommand::SendPacket {
        conn: c1,
        packet: pkt.clone(),
    })
    .unwrap();
    assert!(matches!(
        rt.try_send(NetworkCommand::SendPacket {
            conn: c1,
            packet: pkt.clone(),
        }),
        Err(NetworkError::QueueFull {
            queue: "outbound",
            ..
        })
    ));

    rt.record_and_emit_inbound(NetworkEvent::PacketReceived {
        conn: c1,
        packet: pkt,
    })
    .unwrap();
    let mut drained = Vec::new();
    assert_eq!(rt.poll_events(&mut drained), 1);

    let mut watch = rt.shutdown_watcher();
    rt.spawn_supervised(async move {
        let _ = watch.changed().await;
    })
    .unwrap();

    rt.shutdown(Duration::from_secs(2)).await;
    let snap = rt.diagnostics_snapshot();
    assert_eq!(snap.state, NetworkState::Stopped);
    assert_eq!(snap.active_connections, 0);
    assert_eq!(snap.task_count, 0);
}

#[test]
fn networking_subsystem_mounts_in_hg_core_engine() {
    let sub = NetworkingEngineSubsystem::new(NetworkConfig::default()).unwrap();
    let mut engine = Engine::builder(EngineConfig::default())
        .unwrap()
        .register_subsystem(sub)
        .unwrap()
        .build()
        .unwrap();
    engine
        .register_budget_subsystem(
            NETWORKING_ENGINE_SUBSYSTEM_ID,
            SubsystemBudgetLimit {
                soft_limit_bytes: 2 * 1024 * 1024,
                hard_limit_bytes: 8 * 1024 * 1024,
            },
        )
        .unwrap();

    engine.initialize().unwrap();
    engine.start().unwrap();
    let _ = engine.step_frame(Duration::from_millis(60)).unwrap();

    let snap = engine
        .subsystems()
        .get::<NetworkingEngineSubsystem>()
        .unwrap()
        .diagnostics_snapshot();
    assert_eq!(snap.state, NetworkState::Running);
    assert!(engine
        .diagnostics()
        .registry()
        .snapshot()
        .iter()
        .any(|m| m.name == "hg.network.active_connections"));

    engine.shutdown().unwrap();
    let after = engine
        .subsystems()
        .get::<NetworkingEngineSubsystem>()
        .unwrap()
        .diagnostics_snapshot();
    assert_eq!(after.state, NetworkState::Stopped);
}

#[cfg(feature = "quinn-quic")]
#[test]
fn quic_tls_builders_enforce_strict_config_without_bundled_keys() {
    use hg_networking::quic;
    use rustls::RootCertStore;
    use rustls_pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

    quic::ensure_ring_provider();
    quic::ensure_ring_provider(); // idempotent

    // Empty root store builds cleanly without disabling cert verification.
    let client_cfg = quic::build_client_config(RootCertStore::empty());
    assert!(client_cfg.is_ok());

    // Invalid/empty server cert material fails closed.
    let dummy_key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(vec![0u8; 32]));
    assert!(quic::build_server_config(Vec::new(), dummy_key, 16).is_err());
}
