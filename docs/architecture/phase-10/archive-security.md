# Archive Security

Implemented in `engines/hg-mod-engine/src/archive/mod.rs` and `src/package/mod.rs`.

- Validates archives **in memory** before writing any file to disk (`read_and_validate_archive`).
- Rejects symlinks, non-regular files, and Windows reparse points (`FILE_ATTRIBUTE_REPARSE_POINT`).
- Rejects `..`, `.`, leading slashes, drive letters, alternate data streams (`:`), NUL bytes, control chars, trailing dots/spaces, and Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`).
- Detects both exact duplicates and **case-insensitive** file/directory collisions (`assets/Foo.txt` vs `assets/foo.txt`).
- Enforces default limits using checked arithmetic: `32 MiB` compressed package, `64 MiB` total uncompressed, `16 MiB` single entry, `512` entries, `100:1` compression ratio for entries `> 64 KiB`.
- Writes files into a `.{name}.hgmod-staging` sibling directory, backs up any prior install, swaps atomically, and rolls back on failure.
