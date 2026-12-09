# SQLite Schema

- `0001_initial.sql` is the canonical `STRICT` initial schema (`PRAGMA user_version = 1`), initialized in one transaction by `src/db/mod.rs`.
- `0002_high_precision_monitor.sql` (`PRAGMA user_version = 2`) upgrades Form 4 classification (`aff_10b5_1`, `is_officer`, `tx_class`), adds `sec_acute_events`, and extends `edgar_filing_text_diffs`, `ticker_event_links`, and `prediction_snapshots`.
- All tables use SQLite `STRICT` typing, composite/covering indexes aligned to query patterns, and `ON DELETE CASCADE` on ticker-scoped tables.
