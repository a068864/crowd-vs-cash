CREATE TABLE IF NOT EXISTS tickers (
    symbol          TEXT PRIMARY KEY,
    name            TEXT NOT NULL,
    cik             TEXT,
    wiki_slug       TEXT,
    trends_query    TEXT,
    gdelt_query     TEXT,
    is_macro_etf    INTEGER NOT NULL DEFAULT 0,
    added_at        INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS ticker_event_links (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    venue           TEXT NOT NULL CHECK (venue IN ('polymarket', 'kalshi', 'manifold')),
    external_id     TEXT NOT NULL,
    title           TEXT NOT NULL,
    relation        TEXT NOT NULL DEFAULT 'macro' CHECK (relation IN ('bullish', 'bearish', 'macro')),
    active          INTEGER NOT NULL DEFAULT 1,
    UNIQUE(symbol, venue, external_id)
) STRICT;

CREATE TABLE IF NOT EXISTS daily_metrics (
    symbol              TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    trade_date          TEXT NOT NULL,
    wiki_views          INTEGER,
    gdelt_vol_share     REAL,
    gdelt_tone          REAL,
    finra_short_vol     REAL,
    finra_total_vol     REAL,
    finra_short_ratio   REAL,
    close_price         REAL,
    volume              REAL,
    trends_index        REAL,
    analyst_buy_pct     REAL,
    analyst_count       INTEGER,
    updated_at          INTEGER NOT NULL,
    PRIMARY KEY (symbol, trade_date)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_daily_metrics_symbol_date ON daily_metrics(symbol, trade_date DESC);

CREATE TABLE IF NOT EXISTS insider_transactions (
    accession_no    TEXT NOT NULL,
    line_idx        INTEGER NOT NULL,
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    filing_date     TEXT NOT NULL,
    trade_date      TEXT NOT NULL,
    insider_name    TEXT NOT NULL,
    insider_title   TEXT NOT NULL,
    tx_code         TEXT NOT NULL CHECK (tx_code IN ('P', 'S')),
    shares          REAL NOT NULL,
    price           REAL NOT NULL,
    usd_value       REAL NOT NULL,
    is_10b5_1       INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (accession_no, line_idx)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_insider_symbol_date ON insider_transactions(symbol, trade_date DESC);

CREATE TABLE IF NOT EXISTS prediction_snapshots (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    link_id         INTEGER NOT NULL REFERENCES ticker_event_links(id) ON DELETE CASCADE,
    captured_at     INTEGER NOT NULL,
    yes_prob        REAL NOT NULL,
    volume_usd      REAL,
    spread          REAL
) STRICT;
CREATE INDEX IF NOT EXISTS idx_pred_link_time ON prediction_snapshots(link_id, captured_at DESC);

CREATE TABLE IF NOT EXISTS text_evidence (
    id              TEXT PRIMARY KEY,
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    source          TEXT NOT NULL,
    published_at    INTEGER NOT NULL,
    title_or_text   TEXT NOT NULL,
    url             TEXT,
    raw_tone        REAL
) STRICT;
CREATE INDEX IF NOT EXISTS idx_evidence_symbol_time ON text_evidence(symbol, published_at DESC);

CREATE TABLE IF NOT EXISTS raw_http_cache (
    cache_key       TEXT PRIMARY KEY,
    etag            TEXT,
    body_text       TEXT NOT NULL,
    fetched_at      INTEGER NOT NULL,
    expires_at      INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS api_quota_ledger (
    source          TEXT NOT NULL,
    period_key      TEXT NOT NULL,
    call_count      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (source, period_key)
) STRICT;
