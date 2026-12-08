CREATE TABLE IF NOT EXISTS tickers (
    symbol          TEXT PRIMARY KEY,
    name            TEXT NOT NULL,
    cik             TEXT,
    wiki_slug       TEXT,
    added_at        INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS ticker_event_links (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    venue           TEXT NOT NULL CHECK (venue IN ('polymarket', 'kalshi')),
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
    finra_short_vol     REAL,
    finra_total_vol     REAL,
    finra_short_ratio   REAL,
    updated_at          INTEGER NOT NULL,
    PRIMARY KEY (symbol, trade_date)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_daily_metrics_symbol_date ON daily_metrics(symbol, trade_date DESC);

CREATE TABLE IF NOT EXISTS insider_transactions (
    accession_no        TEXT NOT NULL,
    line_idx            INTEGER NOT NULL,
    symbol              TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    filing_date         TEXT NOT NULL,
    trade_date          TEXT NOT NULL,
    insider_name        TEXT NOT NULL,
    insider_title       TEXT NOT NULL,
    tx_code             TEXT NOT NULL CHECK (tx_code IN ('P', 'S')),
    shares              REAL NOT NULL,
    price               REAL NOT NULL,
    usd_value           REAL NOT NULL,
    is_10b5_1           INTEGER NOT NULL DEFAULT 0,
    is_corporate_insider INTEGER NOT NULL DEFAULT 1,
    is_ten_pct_owner    INTEGER NOT NULL DEFAULT 0,
    ownership_type      TEXT NOT NULL DEFAULT 'D',
    nature_of_ownership TEXT,
    post_tx_shares      REAL,
    rpt_owner_cik       TEXT,
    is_amendment        INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (accession_no, line_idx)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_insider_symbol_date ON insider_transactions(symbol, trade_date DESC);

CREATE TABLE IF NOT EXISTS insider_sync_meta (
    symbol                     TEXT PRIMARY KEY REFERENCES tickers(symbol) ON DELETE CASCADE,
    skipped_non_issuer_filings INTEGER NOT NULL DEFAULT 0,
    truncated_by_fetch_cap     INTEGER NOT NULL DEFAULT 0,
    updated_at                 INTEGER NOT NULL
) STRICT;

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
    url             TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS idx_evidence_symbol_time ON text_evidence(symbol, published_at DESC);

CREATE TABLE IF NOT EXISTS raw_http_cache (
    cache_key       TEXT PRIMARY KEY,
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

CREATE TABLE IF NOT EXISTS sec_xbrl_quarters (
    symbol               TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    period_end           TEXT NOT NULL,
    fiscal_period        TEXT NOT NULL,
    form                 TEXT NOT NULL,
    revenue_usd          REAL,
    eps_diluted          REAL,
    filed_date           TEXT,
    updated_at           INTEGER NOT NULL,
    operating_income_usd REAL,
    da_usd               REAL,
    net_income_usd       REAL,
    ocf_usd              REAL,
    capex_usd            REAL,
    buybacks_usd         REAL,
    cash_st_inv_usd      REAL,
    total_debt_usd       REAL,
    equity_usd           REAL,
    diluted_shares       REAL,
    currency             TEXT,
    PRIMARY KEY (symbol, period_end, fiscal_period)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_sec_xbrl_symbol_end ON sec_xbrl_quarters(symbol, period_end DESC);

CREATE TABLE IF NOT EXISTS analyst_recommendations (
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    period          TEXT NOT NULL,
    strong_buy      INTEGER NOT NULL,
    buy             INTEGER NOT NULL,
    hold            INTEGER NOT NULL,
    sell            INTEGER NOT NULL,
    strong_sell     INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    PRIMARY KEY (symbol, period)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_analyst_rec_symbol_period ON analyst_recommendations(symbol, period DESC);

CREATE TABLE IF NOT EXISTS earnings_records (
    symbol              TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    period              TEXT NOT NULL,
    record_type         TEXT NOT NULL CHECK (record_type IN ('surprise', 'upcoming')),
    quarter             INTEGER,
    year                INTEGER,
    actual_eps          REAL,
    estimate_eps        REAL,
    surprise            REAL,
    surprise_pct        REAL,
    revenue_estimate    REAL,
    revenue_actual      REAL,
    hour                TEXT,
    updated_at          INTEGER NOT NULL,
    PRIMARY KEY (symbol, period, record_type)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_earnings_symbol_period ON earnings_records(symbol, period DESC);

CREATE TABLE IF NOT EXISTS cftc_cot_reports (
    contract_code   TEXT NOT NULL,
    report_date     TEXT NOT NULL,
    market_name     TEXT NOT NULL,
    open_interest   REAL NOT NULL,
    noncomm_long    REAL NOT NULL,
    noncomm_short   REAL NOT NULL,
    noncomm_net     REAL NOT NULL,
    comm_long       REAL,
    comm_short      REAL,
    updated_at      INTEGER NOT NULL,
    PRIMARY KEY (contract_code, report_date)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_cftc_contract_date ON cftc_cot_reports(contract_code, report_date DESC);

CREATE TABLE IF NOT EXISTS market_quotes (
    symbol          TEXT PRIMARY KEY REFERENCES tickers(symbol) ON DELETE CASCADE,
    source          TEXT NOT NULL,
    price           REAL NOT NULL,
    change          REAL,
    change_pct      REAL,
    high            REAL,
    low             REAL,
    open            REAL,
    prev_close      REAL,
    quote_ts        INTEGER,
    updated_at      INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS dossier_snapshots (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    scanned_at_utc  TEXT NOT NULL,
    schema_version  TEXT NOT NULL,
    snapshot_json   TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS idx_dossier_snapshots_symbol_id
    ON dossier_snapshots(symbol, id DESC);

CREATE TABLE IF NOT EXISTS company_valuation_cache (
    symbol                   TEXT PRIMARY KEY REFERENCES tickers(symbol) ON DELETE CASCADE,
    source                   TEXT NOT NULL,
    currency                 TEXT,
    finnhub_industry         TEXT,
    market_cap_usd           REAL,
    shares_outstanding       REAL,
    pe_ttm                   REAL,
    forward_pe               REAL,
    pb_annual                REAL,
    ev_to_fcf_ttm            REAL,
    ev_to_ebitda_ttm         REAL,
    operating_margin_ttm_pct REAL,
    week_52_high             REAL,
    week_52_low              REAL,
    series_json              TEXT,
    updated_at               INTEGER NOT NULL
) STRICT;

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

CREATE TABLE IF NOT EXISTS retail_chatter_daily (
    symbol            TEXT NOT NULL,
    trade_date        TEXT NOT NULL,
    source            TEXT NOT NULL DEFAULT 'apewisdom',
    rank              INTEGER,
    rank_24h_ago      INTEGER,
    mentions_24h      INTEGER,
    mentions_24h_ago  INTEGER,
    upvotes_24h       INTEGER,
    updated_at        INTEGER NOT NULL,
    PRIMARY KEY (symbol, trade_date, source)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_retail_chatter_symbol_date
    ON retail_chatter_daily(symbol, trade_date DESC);

CREATE TABLE IF NOT EXISTS wiki_spike_audits (
    symbol              TEXT PRIMARY KEY REFERENCES tickers(symbol) ON DELETE CASCADE,
    slug                TEXT NOT NULL,
    is_obituary_or_bio  INTEGER NOT NULL DEFAULT 0,
    is_non_company_page INTEGER NOT NULL DEFAULT 0,
    has_cultural_edits  INTEGER NOT NULL DEFAULT 0,
    has_financial_edits INTEGER NOT NULL DEFAULT 0,
    edits_7d            INTEGER NOT NULL DEFAULT 0,
    detail              TEXT,
    updated_at          INTEGER NOT NULL
) STRICT;
