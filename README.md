# HG-Launcher

**HG-Launcher** — *Developed & Crafted by HATTODI*

**HG-Launcher** is a modern, lightweight, hardware-aware Minecraft: Java Edition launcher for Windows 11 (64-bit), developed by **HATTODI**.

© 2026 HATTODI. All Rights Reserved.

## Key Features & Modules

- **Accounts & Security** ([accounts.ts](electron/core/accounts.ts), [security.ts](electron/core/security.ts)):
  - Local Offline Profiles (`OfflinePlayer:<username>` UUID v3) clearly labeled `OFFLINE PROFILE`.
  - Official Microsoft OAuth 2.0 Device Code -> Xbox Live -> XSTS -> Minecraft Services -> Entitlements -> Profile with Windows DPAPI (`safeStorage`) token encryption.
  - Zip-slip path traversal protection, symlink rejection, and max extraction limits (`extractZipSafely`).
- **Instance & Version Manager** ([minecraftManager.ts](electron/core/minecraftManager.ts), [downloader.ts](electron/core/downloader.ts)):
  - Mojang Piston Meta v2 downloads, concurrent + HTTP `Range` resumable & cancellable downloads, SHA-1/SHA-512 verification, `.minecraft` auto-import, integrity check & repair.
  - Clone, rename, backup, export (`.zip`), and import instances with isolated game directories.
- **Modding & HG Modpack Studio** ([modding.ts](electron/core/modding.ts), [modpacks.ts](electron/core/modpacks.ts)):
  - Supports **Vanilla, Fabric, Quilt, Forge, and NeoForge**.
  - Debounced (300 ms) cached Modrinth v2 browser, project details modal (description, gallery, license, release/beta/alpha channels), recursive dependency resolution, update checking, and hardware-checked performance mod catalog (`Sodium`, `Embeddium`, `Lithium`, `FerriteCore`, `ImmediatelyFast`, `Entity Culling`, `ModernFix`, `Dynamic FPS`, `Krypton`, `More Culling`, `Clumps`, `Iris`).
  - `.mrpack` import/export, mod pinning, version diffing, automatic pre-update backups, and rollback.
- **HG World Manager** ([worlds.ts](electron/core/worlds.ts)):
  - Pure-Node binary NBT `level.dat` parser, world size & last-played inspection, ZIP backup/restore/import/export, and `level.dat` / `.mca` corruption detection.
- **HG Game Doctor & Safe Mode** ([gameDoctor.ts](electron/core/gameDoctor.ts)):
  - Evidence-based analyzer for `crash-reports/*.txt`, `logs/latest.log`, Java version mismatches, `OutOfMemoryError`, Mixin conflicts, missing dependencies, shader/GL errors, and corrupted JARs.
  - Non-destructive Safe Mode isolating mods/shaders to `.disabled` with one-click restore.
- **HG Smart Optimizer, Windows Tuning & Performance Lab** ([performance.ts](electron/core/performance.ts)):
  - 5 reversible presets (`Maximum FPS`, `Balanced Performance`, `Visual Quality`, `Integrated GPU Mode`, `Custom`), G1GC / optional Aikar / Java 21+ Generational ZGC presets, `AlwaysPreTouch` / `LargePages`, `options.txt` undo/backup.
  - Memory channel detection (`Win32_PhysicalMemory`), consent-based Windows DirectX GPU preference (`UserGpuPreferences`), process priority, reversible power plan switching, heavy background process viewer, JVM microbenchmarks, SVG frame-time graph, and auto-tuning.
- **Multiplayer** ([multiplayer.ts](electron/core/multiplayer.ts)):
  - Live TCP Server List Ping (SLP) + SRV DNS lookup, MOTD renderer, favicons, mod-mismatch warnings (`modinfo`/`forgeData`), and automatic pause while Minecraft is running.

## Build, Test & Package Commands (Windows 11 x64)

```powershell
# Install dependencies
npm install

# Compile TypeScript & esbuild renderer bundle
npm run build

# Run automated unit & integration tests (13/13 passing)
npm run build:test

# Build HG-Launcher.exe (unpacked + portable) and HG-Launcher-Setup.exe (NSIS)
npm run package:win
```

See [docs/SECURITY-AND-SIGNING.md](docs/SECURITY-AND-SIGNING.md) for Windows Authenticode SHA-256 signing setup (`scripts/sign-binaries.mjs`), publisher verification diagnostics, and SmartScreen notes.
