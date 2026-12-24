# HG Networking Engine — Performance Benchmarks

## Hardware & Configuration

- **CPU:** AMD Ryzen 7 5825U (8C / 16T)
- **RAM:** 16 GB DDR4 (15.34 GiB usable)
- **OS:** Windows 11
- **Command:** `cargo run --release -p hg-networking --example network_bench`
- **Protocol:** 1 warmup iteration + 5 measured runs, `N = 50,000` operations, `64 B` payload

## Measured Results (`--release`)

| Benchmark | Min (ms) | Median (ms) | Max (ms) | Median per op |
|---|---:|---:|---:|---:|
| `packet encode` (`50,000` ops) | 4.155 | **4.422** | 5.739 | ~88.4 ns |
| `packet decode` (`50,000` ops) | 4.817 | **5.201** | 8.783 | ~104.0 ns |
| `duplicate window` (`50,000` ops) | 0.321 | **0.338** | 0.630 | ~6.8 ns |
| `ack tracker + RTT` (`50,000` ops) | 2.646 | **3.093** | 4.326 | ~61.9 ns |
| `delta + interp` (`50,000` ops) | 7.749 | **8.122** | 8.557 | ~162.4 ns |
| `fault loopback` (`50,000` ops) | 8.568 | **9.146** | 10.831 | ~182.9 ns |

## Notes & Limitations

- These microbenchmarks measure CPU framing, reliability tracking, delta/interpolation, and in-memory fault simulation on a single host.
- Real internet latency, jitter, packet loss, TLS 1.3 QUIC handshake/encryption overhead, and multi-client WAN load were **not** benchmarked in this pass.
