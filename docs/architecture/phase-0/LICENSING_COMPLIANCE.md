# HG Platform — Licensing & Open-Source Compliance Policy

> **Phase 0 Read-Only Analysis** | Note: Not legal advice; consult qualified counsel before commercial or closed-source distribution.

## 1. Core Compliance Principles

1. **Exclusive HG Branding, Honest Provenance:** All HG product interfaces, runtime identities, executable names, and internal namespaces use HG branding. HG **never** misrepresents reused third-party code as entirely original HG code and **never** removes legally required copyright notices, license texts, or attributions.
2. **Process Separation as a Licensing Boundary:** Distributing an **LGPL-3.0-or-later** native runtime as a **separate executable** launched via IPC cleanly isolates it from **HG Launcher** (`MIT` licensed), avoiding unintended static-linking obligations on the launcher shell.
3. **Zero Proprietary Game Assets Bundled:** HG Platform will never bundle copyrighted Minecraft assets, bytecode, shaders, or decompiled source. Prepared resources must be generated locally from a player's own legitimately owned copy.
4. **No Third-Party OAuth Client ID Reuse:** External projects' Microsoft Azure app registrations / client IDs do **not** transfer under open-source licenses. HG Platform must register and maintain its own approved Azure app ID.

## 2. License Categories Identified in Evaluated Upstream Components

| Category | License | Key Distribution Obligations |
|---|---|---|
| **Evaluated engine workspace (current)** | `LGPL-3.0-or-later` | If redistributed (modified or unmodified): provide prominent notice, include copies of **GPL-3.0** and **LGPL-3.0**, preserve copyright notices, and ensure recipients can replace/relink modified LGPL portions with corresponding source (LGPL §4). |
| **Earlier pre-transition code (historical)** | `MIT` | Must preserve original copyright and permission notice; verify exact commit provenance before relying on MIT terms rather than LGPL-3.0-or-later. |
| **Graphics / shader translation patches** | `MIT` OR `Apache-2.0` | Preserve MIT/Apache-2.0 notices and license files; document modifications clearly. |
| **Optional high-perf allocator** | `MIT` | Preserve copyright and permission notice. |
| **Optional DX12 shader compiler DLL (`dxcompiler.dll`)** | **Microsoft Software License Terms** + **University of Illinois/NCSA** | Separate proprietary redistributable terms (not covered by MIT/LGPL). Requires bundling license/notice files and distributor indemnification obligations; **optional** (deleting falls back to OS FXC). Verify exact Windows SDK redistributable terms before shipping. |
| **Spatial audio HRTF dataset** | `LGPL-2.0-or-later` (+ academic citation notice) | Keep beside asset with citation and license file; verify compatibility with chosen redistribution model or replace with CC0/original HRTF. |
| **Ported shader / math / utility snippets** | `MIT` / permissive notices | Must preserve per-file copyright headers and license texts in `THIRD_PARTY_NOTICES.md` and beside distributed binaries. |
| **Fonts & icon packs** | `SIL OFL 1.1` / `MIT` / `CC0 1.0` / `CC BY 4.0` | Ship font OFL text; honor CC BY 4.0 attribution; respect trademark boundaries for third-party brand logos. |
| **Previously removed GPL/LGPL items (do NOT reuse)** | `GPL-2.0` / `LGPL-3.0` (derived from external JDK / shader mods) | **Excluded completely.** Never pull historical commits containing removed GPL-tainted ports or derived shader-mod code. |

## 3. Installer & Distribution Requirements

Before shipping any HG Native Runtime build that incorporates third-party open-source components, the HG installer **must** include:

- `LICENSE-HG.txt` (HG Launcher & original HG components)
- `THIRD_PARTY_NOTICES.md` (complete file/crate-level provenance ledger and attributions)
- `LICENSES/` directory containing verbatim copies of every applicable license (`LGPL-3.0.txt`, `GPL-3.0.txt`, `MIT.txt`, `APACHE-2.0.txt`, `OFL-*.txt`, and any optional component notices)
- Source-offer mechanism for any distributed LGPL-covered binary components (linked to matching commit/tag source archives)
- Explicit notice identifying HG's non-affiliation with third-party platform/loader/GPU trademark owners

## 4. Private Provenance Ledger Policy

HG maintains a strict separation between:

- **Internal Engineering Provenance Records (Private):** Exact upstream commit SHAs, crate/file mappings, license transitions, and legal review notes.
- **Public Product Documentation (HG-Branded):** Architecture specifications, HG module guides, and legally required redistribution notices (never stripped or falsified).

## 5. Pre-Phase-1 Compliance Gate

Before importing a single third-party source file into HG:

1. Record exact file path, upstream license, copyright line, and commit SHA in the internal provenance ledger.
2. Verify no file depends on excluded historical GPL/derived code.
3. Confirm distribution strategy: **separate executable** (preferred for clean LGPL boundary) vs. dynamic library vs. clean-room HG implementation.
4. Decide whether to bundle optional proprietary shader-compiler DLLs or rely on OS FXC until legal review approves redistribution terms.
