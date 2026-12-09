-- 0011: Key insider_transactions by (symbol, accession_no, line_idx) so dual-class
-- tickers sharing a CIK (e.g., GOOG/GOOGL, BRK-A/BRK-B) do not overwrite each other's
-- Form 4 history.

CREATE TABLE IF NOT EXISTS insider_transactions_v11 (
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
    PRIMARY KEY (symbol, accession_no, line_idx)
) STRICT;

INSERT INTO insider_transactions_v11
    (accession_no, line_idx, symbol, filing_date, trade_date, insider_name, insider_title,
     tx_code, shares, price, usd_value, is_10b5_1, is_corporate_insider, is_ten_pct_owner,
     ownership_type, nature_of_ownership, post_tx_shares, pre_tx_shares, rpt_owner_cik,
     is_amendment, is_plan_flagged, is_footnote_10b5_1, is_tax_withholding)
SELECT
    accession_no, line_idx, symbol, filing_date, trade_date, insider_name, insider_title,
    tx_code, shares, price, usd_value, is_10b5_1, is_corporate_insider, is_ten_pct_owner,
    ownership_type, nature_of_ownership, post_tx_shares, pre_tx_shares, rpt_owner_cik,
    is_amendment, is_plan_flagged, is_footnote_10b5_1, is_tax_withholding
FROM insider_transactions;

DROP TABLE insider_transactions;
ALTER TABLE insider_transactions_v11 RENAME TO insider_transactions;

CREATE INDEX IF NOT EXISTS idx_insider_symbol_trade_usd
    ON insider_transactions(symbol, trade_date DESC, usd_value DESC);

PRAGMA user_version = 11;
