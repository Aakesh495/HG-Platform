//! Live encrypted TLS 1.3 QUIC two-client + authoritative-server loopback prototype test.
//!
//! Run with:
//! `cargo test -p hg-networking --features quinn-quic --test quic_multiplayer_e2e`
//!
//! Generates an ephemeral RFC 5280 self-signed Ed25519 X.509 v3 certificate directly via `ring`
//! (zero external cert-gen dependencies, zero private keys committed to the repository).

#![cfg(feature = "quinn-quic")]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use hg_networking::quic;
use hg_networking::{DeliveryMode, MessageType, Packet, PROTOCOL_VERSION};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::RootCertStore;

// Minimal ASN.1 DER encoder for an ephemeral self-signed X.509 v3 Ed25519 certificate for localhost.
fn der_len(len: usize, out: &mut Vec<u8>) {
    if len < 0x80 {
        out.push(len as u8);
    } else if len <= 0xff {
        out.push(0x81);
        out.push(len as u8);
    } else {
        out.push(0x82);
        out.push(((len >> 8) & 0xff) as u8);
        out.push((len & 0xff) as u8);
    }
}

fn der_tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 4);
    out.push(tag);
    der_len(body.len(), &mut out);
    out.extend_from_slice(body);
    out
}

fn der_seq(items: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = items.iter().flat_map(|v| v.iter().copied()).collect();
    der_tlv(0x30, &body)
}

fn der_ed25519_alg_id() -> Vec<u8> {
    // OID 1.3.101.112 (id-Ed25519)
    der_seq(&[der_tlv(0x06, &[0x2b, 0x65, 0x70])])
}

fn der_name_cn(cn: &str) -> Vec<u8> {
    let oid_cn = der_tlv(0x06, &[0x55, 0x04, 0x03]);
    let val = der_tlv(0x0c, cn.as_bytes());
    let atv = der_seq(&[oid_cn, val]);
    let rdn = der_tlv(0x31, &atv);
    der_seq(&[rdn])
}

fn generate_ephemeral_localhost_cert() -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("keygen");
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("parse pkcs8");

    // version [0] EXPLICIT INTEGER v3 (2)
    let version = der_tlv(0xa0, &der_tlv(0x02, &[0x02]));
    let serial = der_tlv(0x02, &[0x01]);
    let sig_alg = der_ed25519_alg_id();
    let name = der_name_cn("localhost");
    // Validity: 2025-01-01 to 2035-01-01 (UTCTime)
    let validity = der_seq(&[
        der_tlv(0x17, b"250101000000Z"),
        der_tlv(0x17, b"350101000000Z"),
    ]);
    let mut spki_bits = vec![0x00]; // zero unused bits
    spki_bits.extend_from_slice(kp.public_key().as_ref());
    let spki = der_seq(&[der_ed25519_alg_id(), der_tlv(0x03, &spki_bits)]);

    // Extensions [3] EXPLICIT: SAN DNS:localhost + IP:127.0.0.1
    let dns_localhost = der_tlv(0x82, b"localhost");
    let ip_loopback = der_tlv(0x87, &[127, 0, 0, 1]);
    let san_val = der_seq(&[dns_localhost, ip_loopback]);
    let san_ext = der_seq(&[
        der_tlv(0x06, &[0x55, 0x1d, 0x11]), // OID 2.5.29.17 (subjectAltName)
        der_tlv(0x04, &san_val),
    ]);
    let exts = der_tlv(0xa3, &der_seq(&[san_ext]));

    let tbs = der_seq(&[
        version,
        serial,
        sig_alg.clone(),
        name.clone(),
        validity,
        name,
        spki,
        exts,
    ]);
    let sig = kp.sign(&tbs);
    let mut sig_bits = vec![0x00];
    sig_bits.extend_from_slice(sig.as_ref());
    let cert_der = der_seq(&[tbs, sig_alg, der_tlv(0x03, &sig_bits)]);

    (
        CertificateDer::from(cert_der),
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8.as_ref().to_vec())),
    )
}

#[tokio::test]
async fn quic_two_clients_encrypted_handshake_authoritative_replication_and_disconnect() {
    let (cert, key) = generate_ephemeral_localhost_cert();
    let mut roots = RootCertStore::empty();
    roots.add(cert.clone()).expect("trust ephemeral cert");

    let server_cfg = quic::build_server_config(vec![cert], key, 8).expect("server cfg");
    let server_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let server_ep = quic::bind_server(server_addr, server_cfg).expect("bind server");
    let bound_addr = server_ep.local_addr().expect("local addr");

    let timeout = Duration::from_secs(5);
    let server_task = tokio::spawn(async move {
        let mut clients = Vec::new();
        // Accept 2 authenticated TLS 1.3 QUIC clients.
        for _ in 0..2 {
            let incoming = tokio::time::timeout(timeout, server_ep.accept())
                .await
                .expect("accept timeout")
                .expect("incoming");
            let conn = incoming.await.expect("quic handshake");
            clients.push(conn);
        }

        // Receive one valid input packet and one invalid packet from client 0.
        let mut authoritative_pos: i32 = 0;
        let (_s0, mut r0) = clients[0].accept_bi().await.expect("accept stream 1");
        let p_ok = quic::recv_reliable_packet(&mut r0, PROTOCOL_VERSION, 4096, timeout)
            .await
            .expect("recv valid");
        assert_eq!(p_ok.header.message_type, MessageType::Input);
        if p_ok.payload.len() == 4 {
            let delta = i32::from_be_bytes(p_ok.payload[..4].try_into().unwrap());
            if (-10..=10).contains(&delta) {
                authoritative_pos += delta;
            }
        }
        assert_eq!(authoritative_pos, 5);

        let (_s1, mut r1) = clients[0].accept_bi().await.expect("accept stream 2");
        let p_bad = quic::recv_reliable_packet(&mut r1, PROTOCOL_VERSION, 4096, timeout)
            .await
            .expect("recv invalid");
        if p_bad.payload.len() == 4 {
            let delta = i32::from_be_bytes(p_bad.payload[..4].try_into().unwrap());
            if (-10..=10).contains(&delta) {
                authoritative_pos += delta;
            }
        }
        // Invalid jump (delta=9999) MUST be rejected by server authority!
        assert_eq!(authoritative_pos, 5);

        // Replicate authoritative snapshot (5) to BOTH clients over encrypted QUIC streams.
        let snap_pkt = Packet::new(
            PROTOCOL_VERSION,
            DeliveryMode::ReliableOrdered,
            MessageType::Snapshot,
            1,
            authoritative_pos.to_be_bytes().to_vec(),
        );
        for c in &clients {
            quic::send_reliable_packet(c, &snap_pkt, 4096, timeout)
                .await
                .expect("replicate snapshot");
        }

        // Wait briefly for client 1 clean close notice.
        let closed = tokio::time::timeout(timeout, clients[1].closed())
            .await
            .expect("client 1 close notice");
        assert!(format!("{closed:?}").contains("ApplicationClosed"));
        server_ep.wait_idle().await;
    });

    let c1_cfg = quic::build_client_config(roots.clone()).expect("c1 cfg");
    let c2_cfg = quic::build_client_config(roots).expect("c2 cfg");
    let c1_ep = quic::bind_client(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0), c1_cfg)
        .expect("bind c1");
    let c2_ep = quic::bind_client(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0), c2_cfg)
        .expect("bind c2");

    let c1 = quic::connect(&c1_ep, bound_addr, "localhost", timeout)
        .await
        .expect("c1 connect");
    let c2 = quic::connect(&c2_ep, bound_addr, "localhost", timeout)
        .await
        .expect("c2 connect");

    // Client 1 sends valid move (+5) and invalid teleport (+9999).
    let valid_input = Packet::new(
        PROTOCOL_VERSION,
        DeliveryMode::ReliableOrdered,
        MessageType::Input,
        1,
        5i32.to_be_bytes().to_vec(),
    );
    quic::send_reliable_packet(&c1, &valid_input, 4096, timeout)
        .await
        .expect("send valid");
    let invalid_input = Packet::new(
        PROTOCOL_VERSION,
        DeliveryMode::ReliableOrdered,
        MessageType::Input,
        2,
        9999i32.to_be_bytes().to_vec(),
    );
    quic::send_reliable_packet(&c1, &invalid_input, 4096, timeout)
        .await
        .expect("send invalid");

    // Both clients MUST observe replicated authoritative value 5.
    let (_, mut c1_recv) = c1.accept_bi().await.expect("c1 recv bi");
    let (_, mut c2_recv) = c2.accept_bi().await.expect("c2 recv bi");
    let s1 = quic::recv_reliable_packet(&mut c1_recv, PROTOCOL_VERSION, 4096, timeout)
        .await
        .expect("c1 snap");
    let s2 = quic::recv_reliable_packet(&mut c2_recv, PROTOCOL_VERSION, 4096, timeout)
        .await
        .expect("c2 snap");
    assert_eq!(i32::from_be_bytes(s1.payload.try_into().unwrap()), 5);
    assert_eq!(i32::from_be_bytes(s2.payload.try_into().unwrap()), 5);

    // Clean disconnect of client 2.
    c2.close(0u32.into(), b"bye");
    c1.close(0u32.into(), b"done");
    server_task.await.expect("server task");
}
