# Production Release Packaging (Windows)

Scripts under `packaging/windows/`:
- `package-release.ps1` — stages `dist/HG-Platform-v{version}/` atomically (never removes previous
  release until staging succeeds), includes `HG-Launcher-Rust.exe`, `hg-native.exe`, config
  template (`allowUnsignedLocal: false`), `LICENSES/`, `docs/licensing/`, installer/uninstaller
  scripts, and SHA-256 `release-manifest.json`, then emits a ZIP archive.
- `Install-HG-Platform.ps1` — verifies every file's SHA-256 hash **before** copying; never touches
  `%APPDATA%\HG-Launcher`, Minecraft installations, or launcher databases.
- `Uninstall-HG-Platform.ps1` — refuses to remove directories lacking `release-manifest.json`;
  preserves user data, Minecraft installations, and databases.

Note: `makensis`, `iscc`, `wix`, and `signtool` are **not** installed on this development host;
native `.exe` installer wrapping and Authenticode EV signing remain release-engineering prerequisites
before public binary distribution.
