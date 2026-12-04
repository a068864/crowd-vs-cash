CREATE TABLE IF NOT EXISTS sec_xbrl_quarters (
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    period_end      TEXT NOT NULL,
    fiscal_period   TEXT NOT NULL,
    form            TEXT NOT NULL,
    revenue_usd     REAL,
    eps_diluted     REAL,
    filed_date      TEXT,
    updated_at      INTEGER NOT NULL,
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
