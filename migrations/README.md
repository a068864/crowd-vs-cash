# SQLite Schema

- `0001_initial.sql` is the single canonical `STRICT` schema (`PRAGMA user_version = 1`), initialized in one transaction by `src/db/mod.rs`.
- All 24 tables use SQLite `STRICT` typing and composite/covering indexes aligned to query patterns. Ticker-scoped tables use `ON DELETE CASCADE`, except the four non-FK ticker-scoped tables (`retail_chatter_daily`, `eps_estimate_snapshots`, `ticker_snapshots`, `source_sync_health`), which are explicitly deleted inside `Db::delete_ticker`.
