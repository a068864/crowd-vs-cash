# SQLite Schema

- `0001_initial.sql` is the canonical `STRICT` initial schema (`PRAGMA user_version = 1`), initialized in one transaction by `src/db/mod.rs`.
- `0002_high_precision_monitor.sql` (`PRAGMA user_version = 2`) upgrades Form 4 classification (`aff_10b5_1`, `is_officer`, `tx_class`), adds `sec_acute_events`, and extends `edgar_filing_text_diffs`, `ticker_event_links`, and `prediction_snapshots`.
- `0003_filing_diff_index.sql` (`PRAGMA user_version = 3`) upgrades `idx_filing_diffs_symbol_date` to cover `priority_score DESC` ordering.
- `0004_watchlist_separation.sql` (`PRAGMA user_version = 4`) adds `tickers.watched_at TEXT NULL` and partial index `idx_tickers_watched_at` so entity caching (`watched_at IS NULL`) is orthogonal to active watchlist membership (`watched_at IS NOT NULL`); backfills valid existing rows from `added_at` while excluding `__%` sentinels and unconfirmed ghost rows (`cik IS NULL` with `name` matching `symbol`).
- `0008_item_203_obligation_principal.sql` (`PRAGMA user_version = 8`) adds `sec_acute_events.obligation_principal_usd REAL` for deterministic Form 8-K Item 2.03 principal materiality checks.
- All tables use SQLite `STRICT` typing and composite/covering indexes aligned to query patterns. Ticker-scoped tables use `ON DELETE CASCADE`, except the four non-FK ticker-scoped tables (`retail_chatter_daily`, `eps_estimate_snapshots`, `ticker_snapshots`, `source_sync_health`), which are explicitly deleted inside `Db::delete_ticker`.
