BEGIN IMMEDIATE;

CREATE TABLE IF NOT EXISTS eps_estimate_snapshots (
    symbol          TEXT NOT NULL,
    target_period   TEXT NOT NULL,
    captured_date   TEXT NOT NULL,
    eps_estimate    REAL NOT NULL,
    revenue_est     REAL,
    PRIMARY KEY (symbol, target_period, captured_date)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_eps_snap_symbol_period
    ON eps_estimate_snapshots(symbol, target_period, captured_date DESC);

CREATE INDEX IF NOT EXISTS idx_raw_http_cache_expires
    ON raw_http_cache(expires_at);
CREATE INDEX IF NOT EXISTS idx_retail_chatter_source_date
    ON retail_chatter_daily(source, trade_date ASC);

PRAGMA user_version = 3;
COMMIT;
