-- 0009: Fundamental/forensic engine upgrade.
-- Adds issuer classification, extended XBRL fact columns (all nullable; missing data is
-- never coerced to 0), Form 4 classification columns via table rebuild (SQLite cannot
-- widen an inline CHECK constraint), and filing text-diff storage.

ALTER TABLE tickers ADD COLUMN issuer_class TEXT;

ALTER TABLE sec_xbrl_quarters ADD COLUMN accession_no TEXT;
ALTER TABLE sec_xbrl_quarters ADD COLUMN fact_provenance_json TEXT;
ALTER TABLE sec_xbrl_quarters ADD COLUMN total_assets_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN current_assets_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN current_liabilities_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN accounts_receivable_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN inventory_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN ppe_net_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN goodwill_intangibles_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN operating_lease_liability_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN sbc_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN interest_expense_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN cogs_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN sga_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN total_liabilities_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN dividends_paid_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN acquisitions_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN debt_repayment_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN debt_issuance_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN cash_change_usd REAL;

CREATE TABLE IF NOT EXISTS insider_transactions_v9 (
    accession_no        TEXT NOT NULL,
    line_idx            INTEGER NOT NULL,
    symbol              TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    filing_date         TEXT NOT NULL,
    trade_date          TEXT NOT NULL,
    insider_name        TEXT NOT NULL,
    insider_title       TEXT NOT NULL,
    tx_code             TEXT NOT NULL CHECK (tx_code IN ('P', 'S', 'A', 'M', 'F', 'G', 'C', 'I')),
    shares              REAL NOT NULL,
    price               REAL NOT NULL,
    usd_value           REAL NOT NULL,
    is_10b5_1           INTEGER NOT NULL DEFAULT 0,
    is_corporate_insider INTEGER NOT NULL DEFAULT 1,
    is_ten_pct_owner    INTEGER NOT NULL DEFAULT 0,
    ownership_type      TEXT NOT NULL DEFAULT 'D',
    nature_of_ownership TEXT,
    post_tx_shares      REAL,
    pre_tx_shares       REAL,
    rpt_owner_cik       TEXT,
    is_amendment        INTEGER NOT NULL DEFAULT 0,
    is_plan_flagged     INTEGER NOT NULL DEFAULT 0,
    is_footnote_10b5_1  INTEGER NOT NULL DEFAULT 0,
    is_tax_withholding  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (accession_no, line_idx)
) STRICT;

INSERT INTO insider_transactions_v9
    (accession_no, line_idx, symbol, filing_date, trade_date, insider_name, insider_title,
     tx_code, shares, price, usd_value, is_10b5_1, is_corporate_insider, is_ten_pct_owner,
     ownership_type, nature_of_ownership, post_tx_shares, pre_tx_shares, rpt_owner_cik,
     is_amendment, is_plan_flagged, is_footnote_10b5_1, is_tax_withholding)
SELECT
    accession_no, line_idx, symbol, filing_date, trade_date, insider_name, insider_title,
    tx_code, shares, price, usd_value, is_10b5_1, is_corporate_insider, is_ten_pct_owner,
    ownership_type, nature_of_ownership, post_tx_shares,
    CASE
        WHEN post_tx_shares IS NULL THEN NULL
        WHEN tx_code IN ('S', 'F', 'G') THEN post_tx_shares + shares
        WHEN tx_code IN ('P', 'A', 'M') THEN MAX(post_tx_shares - shares, 0.0)
        ELSE NULL
    END,
    rpt_owner_cik,
    is_amendment, is_10b5_1, is_10b5_1, 0
FROM insider_transactions;

DROP TABLE insider_transactions;
ALTER TABLE insider_transactions_v9 RENAME TO insider_transactions;

CREATE INDEX IF NOT EXISTS idx_insider_symbol_trade_usd
    ON insider_transactions(symbol, trade_date DESC, usd_value DESC);

CREATE TABLE IF NOT EXISTS edgar_filing_text_diffs (
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    form            TEXT NOT NULL,
    period_key      TEXT NOT NULL,
    item_code       TEXT NOT NULL,
    accession_no    TEXT NOT NULL,
    prev_accession  TEXT,
    filing_date     TEXT NOT NULL,
    added_paragraphs INTEGER NOT NULL,
    removed_paragraphs INTEGER NOT NULL,
    jaccard_churn   REAL,
    risk_keywords   TEXT,
    excerpt         TEXT,
    extraction_confidence TEXT NOT NULL,
    provenance_json TEXT NOT NULL,
    updated_at      INTEGER NOT NULL,
    PRIMARY KEY (symbol, form, period_key, item_code)
) STRICT;

PRAGMA user_version = 9;
