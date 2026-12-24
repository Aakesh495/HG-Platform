//! Transport abstractions: deterministic fault-injecting loopback, async TCP/UDP,
//! and optional TLS 1.3 QUIC (`--features quinn-quic`).
//!
//! ## Security Note
//! Plain [`TcpFrameStream`] and [`UdpEndpoint`] do **not** encrypt payloads and are intended
//! strictly for loopback, local LAN, or tunneled environments. For encrypted internet links,
//! enable `--features quinn-quic` and supply caller-managed TLS 1.3 certificates via [`quic`].

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

use crate::error::{NetworkError, NetworkResult};
use crate::protocol::{Packet, PACKET_HEADER_BYTES};

/// Writes a single versioned [`Packet`] to an async byte stream within `timeout`.
pub async fn write_tcp_packet<W: AsyncWrite + Unpin>(
    writer: &mut W,
    packet: &Packet,
    max_packet_bytes: usize,
    timeout: Duration,
) -> NetworkResult<()> {
    let encoded = packet.encode(max_packet_bytes)?;
    tokio::time::timeout(timeout, async {
        writer.write_all(&encoded).await?;
        writer.flush().await?;
        Ok::<(), std::io::Error>(())
    })
    .await
    .map_err(|_| NetworkError::Timeout(timeout))??;
    Ok(())
}

/// Reads a single versioned [`Packet`] from an async byte stream within `timeout`.
///
/// Validates magic, protocol version, tags, and `payload_len` against `max_packet_bytes`
/// **before** allocating the payload buffer.
pub async fn read_tcp_packet<R: AsyncRead + Unpin>(
    reader: &mut R,
    expected_version: u16,
    max_packet_bytes: usize,
    timeout: Duration,
) -> NetworkResult<Packet> {
    tokio::time::timeout(timeout, async {
        let mut header_buf = [0u8; PACKET_HEADER_BYTES];
        match reader.read_exact(&mut header_buf).await {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Err(NetworkError::Disconnected);
            }
            Err(e) => return Err(NetworkError::Io(e)),
        }
        let header = Packet::decode_header(&header_buf, expected_version, max_packet_bytes)?;
        let payload_len = header.payload_len as usize;
        let mut payload = vec![0u8; payload_len];
        if payload_len > 0 {
            match reader.read_exact(&mut payload).await {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    return Err(NetworkError::Disconnected);
                }
                Err(e) => return Err(NetworkError::Io(e)),
            }
        }
        Ok(Packet { header, payload })
    })
    .await
    .map_err(|_| NetworkError::Timeout(timeout))?
}

/// Wrapper around a Tokio TCP listener for reliable ordered streams (unencrypted/LAN).
pub struct TcpTransportListener {
    inner: TcpListener,
}

impl TcpTransportListener {
    /// Binds to `addr` (use `"127.0.0.1:0"` for ephemeral loopback tests).
    pub async fn bind(addr: SocketAddr) -> NetworkResult<Self> {
        let inner = TcpListener::bind(addr).await?;
        Ok(Self { inner })
    }

    /// Returns the local bound socket address.
    pub fn local_addr(&self) -> NetworkResult<SocketAddr> {
        Ok(self.inner.local_addr()?)
    }

    /// Accepts one incoming TCP connection.
    pub async fn accept(&self) -> NetworkResult<(TcpStream, SocketAddr)> {
        Ok(self.inner.accept().await?)
    }
}

/// Connects a TCP client stream with explicit timeout.
pub async fn connect_tcp(addr: SocketAddr, timeout: Duration) -> NetworkResult<TcpStream> {
    tokio::time::timeout(timeout, TcpStream::connect(addr))
        .await
        .map_err(|_| NetworkError::Timeout(timeout))?
        .map_err(NetworkError::Io)
}

/// Bounded Tokio UDP endpoint for unreliable datagrams (unencrypted/LAN).
pub struct UdpEndpoint {
    socket: UdpSocket,
    expected_version: u16,
    max_packet_bytes: usize,
    recv_scratch: Vec<u8>,
}

impl UdpEndpoint {
    /// Binds a UDP socket enforcing `max_packet_bytes` on send and receive.
    pub async fn bind(
        addr: SocketAddr,
        expected_version: u16,
        max_packet_bytes: usize,
    ) -> NetworkResult<Self> {
        let socket = UdpSocket::bind(addr).await?;
        Ok(Self {
            socket,
            expected_version,
            max_packet_bytes,
            recv_scratch: vec![0u8; max_packet_bytes + 1],
        })
    }

    /// Local bound socket address.
    pub fn local_addr(&self) -> NetworkResult<SocketAddr> {
        Ok(self.socket.local_addr()?)
    }

    /// Sends one validated encoded packet to `target`.
    pub async fn send_packet(&self, packet: &Packet, target: SocketAddr) -> NetworkResult<usize> {
        let encoded = packet.encode(self.max_packet_bytes)?;
        let sent = self.socket.send_to(&encoded, target).await?;
        Ok(sent)
    }

    /// Receives and validates one packet from any peer within `timeout`.
    pub async fn recv_packet(&mut self, timeout: Duration) -> NetworkResult<(Packet, SocketAddr)> {
        let (len, from) =
            tokio::time::timeout(timeout, self.socket.recv_from(&mut self.recv_scratch))
                .await
                .map_err(|_| NetworkError::Timeout(timeout))??;
        if len > self.max_packet_bytes {
            return Err(NetworkError::PayloadTooLarge {
                size: len,
                max_bytes: self.max_packet_bytes,
            });
        }
        let packet = Packet::decode(
            &self.recv_scratch[..len],
            self.expected_version,
            self.max_packet_bytes,
        )?;
        Ok((packet, from))
    }
}

/// Deterministic fault-injection parameters for [`MemoryLoopbackTransport`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaultConfig {
    /// Probability in `[0.0, 1.0]` of dropping a packet.
    pub drop_rate: f64,
    /// Probability in `[0.0, 1.0]` of duplicating a packet once.
    pub duplicate_rate: f64,
    /// Probability in `[0.0, 1.0]` of swapping adjacent queued packets to simulate reordering.
    pub reorder_rate: f64,
    /// Seed for deterministic xorshift64 pseudo-random decisions.
    pub seed: u64,
    /// Maximum buffered packets before applying backpressure.
    pub queue_capacity: usize,
}

impl Default for FaultConfig {
    fn default() -> Self {
        Self {
            drop_rate: 0.0,
            duplicate_rate: 0.0,
            reorder_rate: 0.0,
            seed: 0x9E37_79B9_7F4A_7C15,
            queue_capacity: 256,
        }
    }
}

/// Deterministic, dependency-free loopback queue simulating loss, duplication, and reordering.
pub struct MemoryLoopbackTransport {
    faults: FaultConfig,
    rng_state: u64,
    queue: VecDeque<Vec<u8>>,
    dropped: u64,
    duplicated: u64,
    reordered: u64,
}

impl MemoryLoopbackTransport {
    /// Creates a new fault-injecting loopback transport.
    pub fn new(faults: FaultConfig) -> Self {
        let seed = if faults.seed == 0 {
            0xA076_1D64_78BD_642F
        } else {
            faults.seed
        };
        Self {
            faults,
            rng_state: seed,
            queue: VecDeque::with_capacity(faults.queue_capacity.min(256)),
            dropped: 0,
            duplicated: 0,
            reordered: 0,
        }
    }

    fn next_unit(&mut self) -> f64 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_state = x;
        (x as f64) / (u64::MAX as f64)
    }

    /// Submits an encoded packet through fault simulation into the bounded queue.
    pub fn send_bytes(&mut self, bytes: Vec<u8>, max_packet_bytes: usize) -> NetworkResult<()> {
        if bytes.len() > max_packet_bytes {
            return Err(NetworkError::PayloadTooLarge {
                size: bytes.len(),
                max_bytes: max_packet_bytes,
            });
        }
        if self.next_unit() < self.faults.drop_rate {
            self.dropped = self.dropped.saturating_add(1);
            return Ok(());
        }
        if self.queue.len() >= self.faults.queue_capacity {
            return Err(NetworkError::QueueFull {
                queue: "loopback",
                capacity: self.faults.queue_capacity,
            });
        }
        let dup = self.next_unit() < self.faults.duplicate_rate
            && self.queue.len() + 1 < self.faults.queue_capacity;
        self.queue.push_back(bytes.clone());
        if dup {
            self.queue.push_back(bytes);
            self.duplicated = self.duplicated.saturating_add(1);
        }
        if self.queue.len() >= 2 && self.next_unit() < self.faults.reorder_rate {
            let last = self.queue.len() - 1;
            self.queue.swap(last, last - 1);
            self.reordered = self.reordered.saturating_add(1);
        }
        Ok(())
    }

    /// Pops the next queued raw packet frame if available.
    pub fn recv_bytes(&mut self) -> Option<Vec<u8>> {
        self.queue.pop_front()
    }

    /// Number of currently queued frames.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Total frames intentionally dropped by fault injection.
    pub const fn dropped_count(&self) -> u64 {
        self.dropped
    }

    /// Total frames intentionally duplicated by fault injection.
    pub const fn duplicated_count(&self) -> u64 {
        self.duplicated
    }

    /// Total adjacent frame swaps performed to simulate reordering.
    pub const fn reordered_count(&self) -> u64 {
        self.reordered
    }
}

/// Optional TLS 1.3 QUIC transport backed by `quinn` + `rustls` (`ring` crypto provider).
///
/// No private keys or insecure certificate-verification bypasses are bundled in this crate.
/// Callers must supply explicit DER certificates and PKCS#8 keys (or a trusted `RootCertStore`).
#[cfg(feature = "quinn-quic")]
pub mod quic {
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::time::Duration;

    use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
    use quinn::{ClientConfig, Connection, Endpoint, ServerConfig};
    use rustls::RootCertStore;
    use rustls_pki_types::{CertificateDer, PrivateKeyDer};

    use crate::error::{NetworkError, NetworkResult};
    use crate::protocol::{Packet, PACKET_HEADER_BYTES};

    /// Ensures the `ring` crypto provider is installed for `rustls` (idempotent).
    pub fn ensure_ring_provider() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }

    /// Builds a TLS 1.3 QUIC server configuration from caller-supplied certificate chain and key.
    pub fn build_server_config(
        cert_chain: Vec<CertificateDer<'static>>,
        private_key: PrivateKeyDer<'static>,
        max_concurrent_bidi_streams: u32,
    ) -> NetworkResult<ServerConfig> {
        ensure_ring_provider();
        let mut tls_cfg = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(cert_chain, private_key)
            .map_err(|e| NetworkError::Transport(format!("invalid QUIC server TLS config: {e}")))?;
        tls_cfg.alpn_protocols = vec![b"hg-net-1".to_vec()];
        let quic_tls = QuicServerConfig::try_from(tls_cfg)
            .map_err(|e| NetworkError::Transport(format!("quinn server TLS error: {e}")))?;
        let mut server_cfg = ServerConfig::with_crypto(Arc::new(quic_tls));
        let mut transport = quinn::TransportConfig::default();
        transport.max_concurrent_bidi_streams(max_concurrent_bidi_streams.into());
        server_cfg.transport_config(Arc::new(transport));
        Ok(server_cfg)
    }

    /// Builds a TLS 1.3 QUIC client configuration trusting **only** `roots` (strict verification).
    pub fn build_client_config(roots: RootCertStore) -> NetworkResult<ClientConfig> {
        ensure_ring_provider();
        let mut tls_cfg = rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        tls_cfg.alpn_protocols = vec![b"hg-net-1".to_vec()];
        let quic_tls = QuicClientConfig::try_from(tls_cfg)
            .map_err(|e| NetworkError::Transport(format!("quinn client TLS error: {e}")))?;
        Ok(ClientConfig::new(Arc::new(quic_tls)))
    }

    /// Binds a QUIC server endpoint on `addr`.
    pub fn bind_server(addr: SocketAddr, config: ServerConfig) -> NetworkResult<Endpoint> {
        Endpoint::server(config, addr).map_err(NetworkError::Io)
    }

    /// Binds a QUIC client endpoint on `bind_addr` using strict `config`.
    pub fn bind_client(bind_addr: SocketAddr, config: ClientConfig) -> NetworkResult<Endpoint> {
        let mut endpoint = Endpoint::client(bind_addr).map_err(NetworkError::Io)?;
        endpoint.set_default_client_config(config);
        Ok(endpoint)
    }

    /// Connects to a QUIC server with explicit handshake timeout.
    pub async fn connect(
        endpoint: &Endpoint,
        server_addr: SocketAddr,
        server_name: &str,
        timeout: Duration,
    ) -> NetworkResult<Connection> {
        let connecting = endpoint
            .connect(server_addr, server_name)
            .map_err(|e| NetworkError::Transport(format!("QUIC connect setup failed: {e}")))?;
        tokio::time::timeout(timeout, connecting)
            .await
            .map_err(|_| NetworkError::Timeout(timeout))?
            .map_err(|e| NetworkError::Transport(format!("QUIC handshake failed: {e}")))
    }

    /// Sends an encoded versioned [`Packet`] over an unreliable QUIC datagram (RFC 9221).
    pub fn send_datagram(
        conn: &Connection,
        packet: &Packet,
        max_packet_bytes: usize,
    ) -> NetworkResult<()> {
        let encoded = packet.encode(max_packet_bytes)?;
        conn.send_datagram(encoded.into())
            .map_err(|e| NetworkError::Transport(format!("QUIC datagram send failed: {e}")))
    }

    /// Receives and validates an unreliable QUIC datagram within `timeout`.
    pub async fn recv_datagram(
        conn: &Connection,
        expected_version: u16,
        max_packet_bytes: usize,
        timeout: Duration,
    ) -> NetworkResult<Packet> {
        let data = tokio::time::timeout(timeout, conn.read_datagram())
            .await
            .map_err(|_| NetworkError::Timeout(timeout))?
            .map_err(|e| NetworkError::Transport(format!("QUIC datagram recv failed: {e}")))?;
        if data.len() > max_packet_bytes {
            return Err(NetworkError::PayloadTooLarge {
                size: data.len(),
                max_bytes: max_packet_bytes,
            });
        }
        Packet::decode(&data, expected_version, max_packet_bytes)
    }

    /// Sends a versioned [`Packet`] over a reliable bidirectional QUIC stream and finishes send.
    pub async fn send_reliable_packet(
        conn: &Connection,
        packet: &Packet,
        max_packet_bytes: usize,
        timeout: Duration,
    ) -> NetworkResult<()> {
        let encoded = packet.encode(max_packet_bytes)?;
        tokio::time::timeout(timeout, async {
            let (mut send, _recv) = conn
                .open_bi()
                .await
                .map_err(|e| NetworkError::Transport(format!("QUIC open_bi failed: {e}")))?;
            send.write_all(&encoded)
                .await
                .map_err(|e| NetworkError::Transport(format!("QUIC stream write failed: {e}")))?;
            send.finish()
                .map_err(|e| NetworkError::Transport(format!("QUIC stream finish failed: {e}")))?;
            Ok::<(), NetworkError>(())
        })
        .await
        .map_err(|_| NetworkError::Timeout(timeout))?
    }

    /// Reads one versioned [`Packet`] from a QUIC receive stream with pre-allocation size cap.
    pub async fn recv_reliable_packet(
        recv: &mut quinn::RecvStream,
        expected_version: u16,
        max_packet_bytes: usize,
        timeout: Duration,
    ) -> NetworkResult<Packet> {
        tokio::time::timeout(timeout, async {
            let mut header_buf = [0u8; PACKET_HEADER_BYTES];
            recv.read_exact(&mut header_buf)
                .await
                .map_err(|e| NetworkError::Transport(format!("QUIC header read failed: {e}")))?;
            let header = Packet::decode_header(&header_buf, expected_version, max_packet_bytes)?;
            let mut payload = vec![0u8; header.payload_len as usize];
            if !payload.is_empty() {
                recv.read_exact(&mut payload).await.map_err(|e| {
                    NetworkError::Transport(format!("QUIC payload read failed: {e}"))
                })?;
            }
            Ok(Packet { header, payload })
        })
        .await
        .map_err(|_| NetworkError::Timeout(timeout))?
    }
}
