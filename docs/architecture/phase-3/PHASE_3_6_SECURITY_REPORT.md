# Phase 3.6 Security Report — Signed Release & Update Manifest Verification

## Objective
Implement a fail-closed foundation for verifying signed release and update manifests and their artifacts using vetted cryptography, with zero new third-party crates added to `Cargo.lock`.

## Implementation Summary
Added `crates/hg-security/src/manifest.rs` (MIT-licensed, zero dependency on LGPL engine crates) and re-exported its public API from `crates/hg-security/src/lib.rs`.

### Cryptographic Design
- **Signature algorithm:** Ed25519 via `ring::signature::ED25519` (`ring 0.17.14`, already present in `Cargo.lock` and clarified as `MIT AND ISC AND OpenSSL` in `deny.toml`).
- **Domain separation & canonical signing:** Signatures verify `b"HG-RELEASE-MANIFEST-V1\0" || manifest_json.as_bytes()`, avoiding JSON key-reordering or re-serialization ambiguity.
- **Artifact digest:** Streaming SHA-256 verification (`sha2`) paired with exact byte-size enforcement (stops reading early if a file exceeds declared `size_bytes`).
- **Zero auto-execution / zero bypass:** The module only verifies manifests and artifact bytes; it never downloads or executes binaries and offers no insecure fallback path.

### Strict Fail-Closed Policy Checks
1. Maximum raw envelope size (`1 MiB`) and strict JSON parsing (`#[serde(deny_unknown_fields)]`).
2. Schema version (`1`) and algorithm (`"ed25519"` only).
3. Trusted key ring lookup (`TrustedKeyRing`) with revocation flags and `not_before`/`not_after` validity windows supporting seamless key rotation.
4. Manifest validity window (`issued_at_unix_secs` with bounded clock skew, `expires_at_unix_secs`).
5. Strict `MAJOR.MINOR.PATCH` semantic version parsing and anti-rollback enforcement (`min_version`, `min_sequence`).
6. Product and channel matching.
7. Artifact metadata validation: 1..=64 artifacts, unique IDs and leaf filenames (no path separators or traversal), bounded `size_bytes` (1..=4 GiB), 64-char hex SHA-256, and HTTPS-only URLs without userinfo (plus optional `allowed_hosts` allowlist).

## Files Modified
- `Cargo.toml` (promoted existing locked `ring = "0.17"` to `[workspace.dependencies]`)
- `Cargo.lock` (3 existing crates wired into `hg-security`: `ring`, `serde`, `thiserror`; zero new crates downloaded)
- `crates/hg-security/Cargo.toml`
- `crates/hg-security/src/lib.rs`

## Files Created
- `crates/hg-security/src/manifest.rs`
- `docs/architecture/phase-3/PHASE_3_6_SECURITY_REPORT.md`

## Tests Added (8 new tests in `hg_security::manifest::tests`)
- `valid_manifest_and_artifact_verify_end_to_end`
- `rejects_invalid_signature_and_modified_manifest`
- `rejects_modified_artifact_bytes_and_file`
- `rejects_unknown_revoked_and_expired_keys`
- `supports_key_rotation_with_multiple_trusted_keys`
- `rejects_unsupported_algorithm_and_malformed_unknown_fields`
- `rejects_expired_manifest_and_rollbacks`
- `rejects_non_https_urls_disallowed_hosts_and_traversal_filenames`

## Verification Results
- `cargo fmt --all -- --check`: PASS
- `cargo clippy -p hg-security --all-targets -- -D warnings`: PASS
- `cargo test -p hg-security`: 11 passed, 0 failed, 0 ignored
- `cargo doc -p hg-security --no-deps`: PASS (0 warnings)
- MIT/LGPL boundary (`cargo tree -p hg-launcher -e normal`): 0 matches for LGPL engine crates

## Residual Risks / Follow-Up
- Provisioning production release signing keys (hardware-backed offline root / CI release key) and wiring live HTTPS manifest fetching into the launcher UI are deferred until release distribution begins.
