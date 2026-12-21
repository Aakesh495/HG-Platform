# Phase 4.7 Implementation Report — Updates & Distribution (Dry-Run First)

## Objective
Wire `hg-security::manifest` to a bounded HTTPS-only manifest fetcher and document the Windows packaging & signing blueprint without embedding private keys or enabling silent auto-execution.

## Changes Made
- **`crates/hg-network/src/lib.rs`:** Added `fetch_and_verify_release_manifest` (enforces HTTPS scheme, rejects URL userinfo, caps streaming body at `MAX_MANIFEST_ENVELOPE_BYTES` = `1 MiB`, verifies fail-closed via `hg_security::verify_signed_manifest`).
- **`apps/hg-launcher/src/ui/settings.rs`:** Added transparent update-verification status badge and note inside the `About` tab.
- **`docs/architecture/phase-4/PACKAGING_BLUEPRINT.md`:** Documented Windows portable ZIP/installer layout, MIT/LGPL separation requirements, Authenticode + offline Ed25519 key ceremony checklist, and fail-closed update flow.

## Tests Added
- `hg_network::tests::manifest_fetch_rejects_non_https_and_userinfo_urls`

## Verification
- `cargo fmt --all -- --check`: PASS
- `cargo clippy -p hg-network -p hg-launcher --all-targets -- -D warnings`: PASS
- `cargo test -p hg-network`: 3 passed, 0 failed
- Zero new external crates added to `Cargo.lock`.
