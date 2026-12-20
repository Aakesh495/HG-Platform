# HG Platform — Database & Migration Safety (Phase 1.1)

## 1. Transactional Schema Migrations (`apps/hg-launcher/src/database/migrations.rs`)

- `PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;` executes outside the transaction (SQLite requirement).
- All `CREATE TABLE`, `ALTER TABLE`, and `PRAGMA user_version = 3` statements execute inside a single `BEGIN IMMEDIATE ... COMMIT` transaction.
- Any unexpected SQL error executes `ROLLBACK;` so partial schema state is never left behind.
- `is_duplicate_column_error()` matches **strictly** SQLite's `"duplicate column name"` error for idempotent `ALTER TABLE ADD COLUMN` statements; all other SQL errors propagate loudly.

## 2. Strict Integrity Checks

- Removed `.unwrap_or_else(|_| "ok".to_string())` fallback from `PRAGMA quick_check(1)` in `connection.rs`.
- Removed `.unwrap_or(0)` error masking on `PRAGMA user_version` in `connection.rs`.
- Both `apply_schema_migrations()` (`PRAGMA integrity_check;`) and backup verification (`PRAGMA quick_check(1);`) fail explicitly on any non-`"ok"` result or SQLite error.

## 3. WAL-Consistent Online Backups

- Replaced blind `fs::copy(db_path, &backup_path)` with **SQLite's Online Backup API** (`rusqlite::backup::Backup`, enabled via `rusqlite` `backup` feature).
- Produces a consistent snapshot even while WAL mode is active with open writer connections.
- Runs `PRAGMA quick_check(1)` on the generated backup file; deletes and rejects any backup that fails verification.
- `rollback_database()` removes stale `-wal` and `-shm` sidecar files before restoring the verified backup file.

## 4. Isolated Test Coverage

- `duplicate_column_error_detection_is_strict` — verifies only duplicate-column errors are ignored and `database is locked` propagates.
- `wal_online_backup_integrity_and_rollback` — creates fresh temp DB, re-migrates idempotently, writes in WAL mode while open, runs online backup, mutates DB, rolls back, verifies restored data.
- `corrupted_database_fails_integrity_and_backup` — verifies corrupted file fails explicitly instead of reporting `"ok"`.
- **Real user database (`%APPDATA%\HG-Launcher\hg-launcher.db`) was never opened or modified.**
