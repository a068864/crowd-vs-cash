CREATE TABLE IF NOT EXISTS dossier_snapshots (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    scanned_at_utc  TEXT NOT NULL,
    schema_version  TEXT NOT NULL,
    snapshot_json   TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS idx_dossier_snapshots_symbol_id
    ON dossier_snapshots(symbol, id DESC);
