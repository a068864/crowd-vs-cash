-- Migration 0002: High-precision patience & disconfirmation monitor
-- Rebuilds insider_transactions with strict 10b5-1 tri-state, officer flag, and typed tx_class;
-- adds sec_acute_events; extends edgar_filing_text_diffs, ticker_event_links, and prediction_snapshots.

CREATE TABLE insider_transactions_v2 (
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

INSERT INTO insider_transactions_v2 (
    accession_no, line_idx, symbol, filing_date, trade_date, insider_name, insider_title,
    tx_code, shares, price, usd_value, is_10b5_1, aff_10b5_1, is_corporate_insider, is_officer,
    is_ten_pct_owner, ownership_type, nature_of_ownership, post_tx_shares, pre_tx_shares,
    rpt_owner_cik, is_amendment, is_plan_flagged, is_footnote_10b5_1, is_tax_withholding, tx_class
)
SELECT
    accession_no,
    line_idx,
    symbol,
    filing_date,
    trade_date,
    insider_name,
    insider_title,
    tx_code,
    shares,
    price,
    usd_value,
    is_10b5_1,
    CASE WHEN is_10b5_1 = 1 THEN 1 ELSE NULL END,
    is_corporate_insider,
    CASE
        WHEN is_corporate_insider = 1
            AND lower(insider_title) NOT IN ('director', 'director, 10% owner', 'insider')
        THEN 1
        ELSE 0
    END,
    is_ten_pct_owner,
    ownership_type,
    nature_of_ownership,
    post_tx_shares,
    pre_tx_shares,
    rpt_owner_cik,
    is_amendment,
    is_plan_flagged,
    is_footnote_10b5_1,
    is_tax_withholding,
    CASE
        WHEN tx_code = 'F' OR is_tax_withholding = 1 THEN 'tax_withholding'
        WHEN tx_code = 'P' AND is_10b5_1 = 1 THEN 'planned_open_market_buy'
        WHEN tx_code = 'P' THEN 'discretionary_open_market_buy'
        WHEN tx_code = 'S' AND is_10b5_1 = 1 THEN 'planned_10b5_1_sell'
        WHEN tx_code = 'S' THEN 'discretionary_open_market_sell'
        ELSE 'derivative_or_grant_mechanic'
    END
FROM insider_transactions;

DROP TABLE insider_transactions;
ALTER TABLE insider_transactions_v2 RENAME TO insider_transactions;

CREATE INDEX IF NOT EXISTS idx_insider_symbol_trade_usd
    ON insider_transactions(symbol, trade_date DESC, usd_value DESC);
CREATE INDEX IF NOT EXISTS idx_insider_symbol_filing_date
    ON insider_transactions(symbol, filing_date);

CREATE TABLE IF NOT EXISTS sec_acute_events (
    symbol              TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    accession_no        TEXT NOT NULL,
    event_kind          TEXT NOT NULL CHECK (
        event_kind IN (
            'item_1_01_material_agreement',
            'item_1_02_termination_agreement',
            'item_2_03_direct_financial_obligation',
            'item_2_04_triggering_event_acceleration',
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
    form                TEXT NOT NULL,
    item_code           TEXT,
    filing_date         TEXT NOT NULL,
    acceptance_datetime TEXT,
    updated_at          INTEGER NOT NULL,
    PRIMARY KEY (symbol, accession_no, event_kind)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_sec_acute_events_symbol_date
    ON sec_acute_events(symbol, filing_date DESC, event_kind ASC);

ALTER TABLE edgar_filing_text_diffs
    ADD COLUMN modal_hardening_count INTEGER NOT NULL DEFAULT 0;
ALTER TABLE edgar_filing_text_diffs
    ADD COLUMN priority_score REAL NOT NULL DEFAULT 0.0;
ALTER TABLE edgar_filing_text_diffs
    ADD COLUMN thesis_drift_excerpt TEXT;

ALTER TABLE ticker_event_links
    ADD COLUMN link_basis TEXT NOT NULL DEFAULT 'macro_proxy'
        CHECK (link_basis IN ('direct_settlement', 'macro_proxy', 'narrative_only'));

ALTER TABLE prediction_snapshots
    ADD COLUMN liquidity_usd REAL;
ALTER TABLE prediction_snapshots
    ADD COLUMN open_interest_usd REAL;

PRAGMA user_version = 2;
