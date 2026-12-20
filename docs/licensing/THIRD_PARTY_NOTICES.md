# Third-Party Notices — HG Platform

HG Platform (Phase 1) is implemented primarily in original Rust code licensed under the **MIT License** (Copyright (c) 2026 HATTODI).

## Direct Open-Source Dependencies

All Rust crates compiled into HG Platform binaries come from crates.io under permissive licenses (primarily MIT, Apache-2.0, BSD-2/3-Clause, MPL-2.0, ISC, Zlib, Unicode-3.0). See `Cargo.lock` and `docs/licensing/LICENSE_INVENTORY.md` for details.

## Upstream Architectural Reference (No Code Copied in Phase 1)

During Phase 0, the open-source **Horizon** Rust voxel engine project (`https://github.com/horizon-rust/horizon`, audited at commit `c2fa48c53ba54f2202b08cdba0fbcaf7ced29711`) was evaluated as a technical reference.

- **Phase 1 status:** **Zero source files** from Horizon were copied into the Phase 1 workspace.
- **License note:** Current Horizon releases are licensed under **GNU LGPL-3.0-or-later** (earlier pre-transition commits carried the MIT license). If any Horizon code is integrated in Phase 2+, its exact copyright notices, license texts (`LGPL-3.0.txt`, `GPL-3.0.txt`, and any applicable third-party notices), and source-availability obligations will be added verbatim prior to redistribution.
- **No proprietary assets:** HG Platform bundles no Minecraft game assets, classes, bytecode, shaders, or decompiled source.
