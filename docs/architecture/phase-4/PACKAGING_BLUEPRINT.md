# HG Platform — Windows Packaging & Release Signing Blueprint

> **Status:** Blueprint only. Production signing keys and live auto-update execution are intentionally deferred until public release distribution begins.

## 1. Release Artifacts (Target Windows x64)
1. **Portable ZIP:**
   - `HG-Launcher-Rust.exe` (MIT)
   - `hg-native.exe` (`LGPL-3.0-or-later`, standalone sibling binary — **must remain separate** to preserve MIT/LGPL boundary)
   - `LICENSE` (MIT), `LICENSE-LGPL-3.0` (`LGPL-3.0-or-later`), and `THIRD_PARTY_NOTICES.txt`
2. **Optional Installer (Future):** Inno Setup or WiX v4 MSI placing both binaries in the same directory with Start Menu shortcut and clean uninstaller (preserving user data under `%APPDATA%\HG-Launcher` unless opted out).

## 2. Cryptographic Signing & Key Ceremony Checklist
1. **Ed25519 Release Manifest Key:**
   - Generate offline on an air-gapped machine; never commit private keys to Git.
   - Embed only the public key bytes + `key_id` + validity window (`not_before`/`not_after`) into `TrustedKeyRing`.
   - Maintain a secondary rotated key ready before expiring the primary key.
2. **Windows Authenticode Code Signing:**
   - Sign both `HG-Launcher-Rust.exe` and `hg-native.exe` with EV/OV certificate + RFC 3161 timestamp server before packaging.
3. **Signed Manifest Generation:**
   - Build canonical `ReleaseManifest` JSON (`schema_version = 1`, monotonic `sequence`, strict `MAJOR.MINOR.PATCH`, `issued_at_unix_secs`, `expires_at_unix_secs`, HTTPS URLs, exact byte size, SHA-256).
   - Sign `b"HG-RELEASE-MANIFEST-V1\0" || manifest_json.as_bytes()` with Ed25519 and publish `SignedReleaseEnvelope` over HTTPS.

## 3. Fail-Closed Update Flow
1. Fetch envelope via `hg_network::fetch_and_verify_release_manifest` (`<= 1 MiB`, HTTPS-only, no userinfo).
2. Verify signature, key revocation/window, expiration, product/channel, and anti-rollback (`min_version`, `min_sequence`).
3. Download artifact to staging path via `hg_network::download_file_verified` and verify SHA-256 + exact byte length.
4. Present release notes and verification status to the user — **never execute downloaded installers automatically**.
