# SQLite migration policy

- Never edit or squash a released migration. Add the next sequential SQL file and register it in `src/db/mod.rs`.
- Each migration runs in one transaction and advances `PRAGMA user_version` in that same transaction.
- Prefer additive, idempotent DDL (`CREATE ... IF NOT EXISTS`). Rebuild tables only when key or constraint changes require it; copy existing rows before dropping the old table.
- Every migration must preserve existing data and have a test that opens a database at the previous `user_version`.
