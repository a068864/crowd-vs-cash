# SQLite Schema

- `0001_initial.sql` is the single canonical `STRICT` schema (`PRAGMA user_version = 1`), initialized in one transaction by `src/db/mod.rs`.
- All tables use SQLite `STRICT` typing, composite/covering indexes aligned to query patterns, and `ON DELETE CASCADE` on ticker-scoped tables.
