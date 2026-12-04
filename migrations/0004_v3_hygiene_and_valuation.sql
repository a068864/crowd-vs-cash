-- v3 Hygiene, Expanded XBRL Fundamentals, Free Valuation Cache, EPS Snapshots, Retail Chatter & Wiki Spike Audits

ALTER TABLE insider_transactions ADD COLUMN is_corporate_insider INTEGER NOT NULL DEFAULT 1;
ALTER TABLE insider_transactions ADD COLUMN is_ten_pct_owner INTEGER NOT NULL DEFAULT 0;
ALTER TABLE insider_transactions ADD COLUMN ownership_type TEXT NOT NULL DEFAULT 'D';
ALTER TABLE insider_transactions ADD COLUMN nature_of_ownership TEXT;
ALTER TABLE insider_transactions ADD COLUMN post_tx_shares REAL;
ALTER TABLE insider_transactions ADD COLUMN rpt_owner_cik TEXT;
ALTER TABLE insider_transactions ADD COLUMN is_amendment INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS insider_sync_meta (
    symbol                     TEXT PRIMARY KEY REFERENCES tickers(symbol) ON DELETE CASCADE,
    skipped_non_issuer_filings INTEGER NOT NULL DEFAULT 0,
    truncated_by_fetch_cap     INTEGER NOT NULL DEFAULT 0,
    updated_at                 INTEGER NOT NULL
) STRICT;

ALTER TABLE sec_xbrl_quarters ADD COLUMN operating_income_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN da_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN net_income_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN ocf_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN capex_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN buybacks_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN cash_st_inv_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN total_debt_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN equity_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN diluted_shares REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN currency TEXT;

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
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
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
