CREATE TABLE IF NOT EXISTS ticker_snapshots (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    symbol              TEXT NOT NULL,
    snapshot_date       TEXT NOT NULL,
    captured_at         TEXT NOT NULL,
    schema_version      INTEGER NOT NULL DEFAULT 1,
    active_flags_json   TEXT NOT NULL,
    metrics_json        TEXT NOT NULL,
    fingerprint         TEXT NOT NULL,
    UNIQUE(symbol, snapshot_date)
) STRICT;

CREATE INDEX IF NOT EXISTS idx_ticker_snapshots_symbol_date
    ON ticker_snapshots(symbol, snapshot_date DESC);

PRAGMA user_version = 8;
