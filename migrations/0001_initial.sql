CREATE TABLE IF NOT EXISTS tickers (
    symbol          TEXT PRIMARY KEY,
    name            TEXT NOT NULL,
    cik             TEXT,
    wiki_slug       TEXT,
    issuer_class    TEXT,
    added_at        INTEGER NOT NULL,
    watched_at      TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS idx_tickers_watched_at
    ON tickers(watched_at) WHERE watched_at IS NOT NULL;

CREATE TABLE IF NOT EXISTS ticker_event_links (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    venue           TEXT NOT NULL CHECK (venue IN ('polymarket', 'kalshi')),
    external_id     TEXT NOT NULL,
    title           TEXT NOT NULL,
    relation        TEXT NOT NULL DEFAULT 'macro' CHECK (relation IN ('bullish', 'bearish', 'macro')),
    url             TEXT,
    active          INTEGER NOT NULL DEFAULT 1,
    link_basis      TEXT NOT NULL DEFAULT 'macro_proxy'
        CHECK (link_basis IN ('direct_settlement', 'macro_proxy', 'narrative_only')),
    UNIQUE(symbol, venue, external_id)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_event_links_symbol_active
    ON ticker_event_links(symbol, id) WHERE active = 1;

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

CREATE TABLE IF NOT EXISTS insider_transactions (
    accession_no         TEXT NOT NULL,
    line_idx             INTEGER NOT NULL,
    symbol               TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    filing_date          TEXT NOT NULL,
    trade_date           TEXT NOT NULL,
    insider_name         TEXT NOT NULL,
    insider_title        TEXT NOT NULL,
    tx_code              TEXT NOT NULL CHECK (tx_code IN ('P', 'S', 'A', 'M', 'F', 'G', 'C', 'I', 'D')),
    shares               REAL NOT NULL,
    price                REAL NOT NULL,
    usd_value            REAL NOT NULL,
    is_10b5_1            INTEGER NOT NULL DEFAULT 0,
    aff_10b5_1           INTEGER CHECK (aff_10b5_1 IS NULL OR aff_10b5_1 IN (0, 1)),
    is_corporate_insider INTEGER NOT NULL DEFAULT 1,
    is_officer           INTEGER NOT NULL DEFAULT 0 CHECK (is_officer IN (0, 1)),
    is_ten_pct_owner     INTEGER NOT NULL DEFAULT 0,
    ownership_type       TEXT NOT NULL DEFAULT 'D',
    nature_of_ownership  TEXT,
    post_tx_shares       REAL,
    pre_tx_shares        REAL,
    rpt_owner_cik        TEXT,
    is_amendment         INTEGER NOT NULL DEFAULT 0,
    is_plan_flagged      INTEGER NOT NULL DEFAULT 0,
    is_footnote_10b5_1   INTEGER NOT NULL DEFAULT 0,
    is_tax_withholding   INTEGER NOT NULL DEFAULT 0,
    tx_class             TEXT NOT NULL DEFAULT 'derivative_or_grant_mechanic' CHECK (
        tx_class IN (
            'discretionary_open_market_buy',
            'planned_open_market_buy',
            'discretionary_open_market_sell',
            'planned_10b5_1_sell',
            'tax_withholding',
            'derivative_or_grant_mechanic'
        )
    ),
    PRIMARY KEY (symbol, accession_no, line_idx)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_insider_symbol_trade_usd
    ON insider_transactions(symbol, trade_date DESC, usd_value DESC);
CREATE INDEX IF NOT EXISTS idx_insider_symbol_filing_date
    ON insider_transactions(symbol, filing_date);

CREATE TABLE IF NOT EXISTS insider_sync_meta (
    symbol                     TEXT PRIMARY KEY REFERENCES tickers(symbol) ON DELETE CASCADE,
    skipped_non_issuer_filings INTEGER NOT NULL DEFAULT 0,
    truncated_by_fetch_cap     INTEGER NOT NULL DEFAULT 0,
    updated_at                 INTEGER NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS prediction_snapshots (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    link_id           INTEGER NOT NULL REFERENCES ticker_event_links(id) ON DELETE CASCADE,
    captured_at       INTEGER NOT NULL,
    yes_prob          REAL NOT NULL,
    volume_usd        REAL,
    spread            REAL,
    liquidity_usd     REAL,
    open_interest_usd REAL
) STRICT;
CREATE INDEX IF NOT EXISTS idx_pred_link_time
    ON prediction_snapshots(link_id, captured_at DESC);

CREATE TABLE IF NOT EXISTS text_evidence (
    id              TEXT NOT NULL,
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    source          TEXT NOT NULL,
    published_at    INTEGER NOT NULL,
    title_or_text   TEXT NOT NULL,
    url             TEXT,
    PRIMARY KEY (symbol, id)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_evidence_symbol_time
    ON text_evidence(symbol, published_at DESC, source);

CREATE TABLE IF NOT EXISTS raw_http_cache (
    cache_key       TEXT PRIMARY KEY,
    body_text       TEXT NOT NULL,
    fetched_at      INTEGER NOT NULL,
    expires_at      INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS idx_raw_http_cache_expires
    ON raw_http_cache(expires_at);

CREATE TABLE IF NOT EXISTS api_quota_ledger (
    source          TEXT NOT NULL,
    period_key      TEXT NOT NULL,
    call_count      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (source, period_key)
) STRICT;

CREATE TABLE IF NOT EXISTS sec_xbrl_quarters (
    symbol                        TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    period_end                    TEXT NOT NULL,
    fiscal_period                 TEXT NOT NULL,
    effective_filed_date          TEXT NOT NULL,
    form                          TEXT NOT NULL,
    revenue_usd                   REAL,
    eps_diluted                   REAL,
    filed_date                    TEXT,
    first_filed_date              TEXT,
    updated_at                    INTEGER NOT NULL,
    operating_income_usd          REAL,
    da_usd                        REAL,
    net_income_usd                REAL,
    ocf_usd                       REAL,
    capex_usd                     REAL,
    buybacks_usd                  REAL,
    cash_st_inv_usd               REAL,
    total_debt_usd                REAL,
    short_term_debt_usd           REAL,
    equity_usd                    REAL,
    basic_shares                  REAL,
    diluted_shares                REAL,
    repurchased_shares            REAL,
    commercial_paper_usd          REAL,
    tax_expense_usd               REAL,
    pretax_income_usd             REAL,
    currency                      TEXT,
    accession_no                  TEXT,
    fact_provenance_json          TEXT,
    total_assets_usd              REAL,
    current_assets_usd            REAL,
    current_liabilities_usd       REAL,
    accounts_receivable_usd       REAL,
    inventory_usd                 REAL,
    ppe_net_usd                   REAL,
    goodwill_intangibles_usd      REAL,
    operating_lease_liability_usd REAL,
    sbc_usd                       REAL,
    interest_expense_usd          REAL,
    cogs_usd                      REAL,
    sga_usd                       REAL,
    total_liabilities_usd         REAL,
    dividends_paid_usd            REAL,
    acquisitions_usd              REAL,
    debt_repayment_usd            REAL,
    debt_issuance_usd             REAL,
    cash_change_usd               REAL,
    preferred_stock_usd           REAL,
    minority_interest_usd         REAL,
    real_estate_gain_on_sale_usd  REAL,
    PRIMARY KEY (symbol, period_end, fiscal_period, effective_filed_date)
) STRICT;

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

CREATE TABLE IF NOT EXISTS cftc_cot_reports (
    contract_code    TEXT NOT NULL,
    report_date      TEXT NOT NULL,
    market_name      TEXT NOT NULL,
    open_interest    REAL NOT NULL,
    noncomm_long     REAL NOT NULL,
    noncomm_short    REAL NOT NULL,
    noncomm_net      REAL NOT NULL,
    comm_long        REAL,
    comm_short       REAL,
    updated_at       INTEGER NOT NULL,
    report_type      TEXT,
    fast_money_long  REAL,
    fast_money_short REAL,
    fast_money_net   REAL,
    slow_money_long  REAL,
    slow_money_short REAL,
    slow_money_net   REAL,
    PRIMARY KEY (contract_code, report_date)
) STRICT;

CREATE TABLE IF NOT EXISTS macro_series_observations (
    series_id        TEXT NOT NULL,
    observation_date TEXT NOT NULL,
    value            REAL NOT NULL,
    fetched_at       INTEGER NOT NULL,
    PRIMARY KEY (series_id, observation_date)
) STRICT;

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
    equity_p_fcf_ttm         REAL,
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
CREATE INDEX IF NOT EXISTS idx_eps_snapshots_captured_date
    ON eps_estimate_snapshots(captured_date);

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
CREATE INDEX IF NOT EXISTS idx_retail_chatter_source_date
    ON retail_chatter_daily(source, trade_date ASC);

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

CREATE TABLE IF NOT EXISTS edgar_filing_text_diffs (
    symbol                TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    form                  TEXT NOT NULL,
    period_key            TEXT NOT NULL,
    item_code             TEXT NOT NULL,
    accession_no          TEXT NOT NULL,
    prev_accession        TEXT,
    filing_date           TEXT NOT NULL,
    added_paragraphs      INTEGER NOT NULL,
    removed_paragraphs    INTEGER NOT NULL,
    jaccard_churn         REAL,
    risk_keywords         TEXT,
    excerpt               TEXT,
    extraction_confidence TEXT NOT NULL,
    provenance_json       TEXT NOT NULL,
    updated_at            INTEGER NOT NULL,
    modal_hardening_count INTEGER NOT NULL DEFAULT 0,
    priority_score        REAL NOT NULL DEFAULT 0.0,
    thesis_drift_excerpt  TEXT,
    PRIMARY KEY (symbol, form, period_key, item_code)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_filing_diffs_symbol_date
    ON edgar_filing_text_diffs(symbol, filing_date DESC, priority_score DESC, form ASC, item_code ASC);

CREATE TABLE IF NOT EXISTS source_sync_health (
    scope               TEXT NOT NULL,
    source_name         TEXT NOT NULL,
    last_good_sync_utc  TEXT,
    last_failure_utc    TEXT,
    failure_kind        TEXT,
    failure_detail      TEXT,
    PRIMARY KEY (scope, source_name)
) STRICT;

CREATE TABLE IF NOT EXISTS sec_acute_events (
    symbol                        TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    accession_no                  TEXT NOT NULL,
    event_kind                    TEXT NOT NULL CHECK (
        event_kind IN (
            'item_1_01_material_agreement',
            'item_1_02_termination_agreement',
            'item_1_03_bankruptcy_receivership',
            'item_1_05_cybersecurity_incident',
            'item_2_03_direct_financial_obligation',
            'item_2_04_triggering_event_acceleration',
            'item_2_06_material_impairments',
            'item_4_01_auditor_change',
            'item_4_02_non_reliance_restatement',
            'item_5_02_officer_director_change',
            'late_filing_nt_10k',
            'late_filing_nt_10q',
            'form_144_planned_sale',
            'ownership_sc_13d',
            'ownership_sc_13g'
        )
    ),
    form                          TEXT NOT NULL,
    item_code                     TEXT,
    filing_date                   TEXT NOT NULL,
    acceptance_datetime           TEXT,
    updated_at                    INTEGER NOT NULL,
    seller_cik                    TEXT,
    seller_name                   TEXT,
    seller_relationship           TEXT,
    planned_shares                REAL,
    planned_value_usd             REAL,
    approx_sale_date              TEXT,
    plan_10b5_1_adoption_date     TEXT,
    is_10b5_1                     INTEGER CHECK (is_10b5_1 IS NULL OR is_10b5_1 IN (0, 1)),
    xml_parsed                    INTEGER NOT NULL DEFAULT 0 CHECK (xml_parsed IN (0, 1)),
    obligation_principal_usd      REAL,
    obligation_distress_indicator INTEGER,
    PRIMARY KEY (symbol, accession_no, event_kind)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_sec_acute_events_symbol_date
    ON sec_acute_events(symbol, filing_date DESC, event_kind ASC);

CREATE TABLE IF NOT EXISTS equity_daily_prices (
    symbol        TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    trade_date    TEXT NOT NULL,
    close_usd     REAL NOT NULL,
    adj_close_usd REAL,
    source        TEXT NOT NULL DEFAULT 'yahoo',
    updated_at    INTEGER NOT NULL,
    split_factor  REAL NOT NULL DEFAULT 1.0 CHECK (split_factor > 0.0),
    PRIMARY KEY (symbol, trade_date)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_equity_daily_prices_sym_date
    ON equity_daily_prices (symbol, trade_date DESC);

PRAGMA user_version = 1;
