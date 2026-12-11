-- Upgrade idx_filing_diffs_symbol_date to cover priority_score ordering for existing v2 databases.
DROP INDEX IF EXISTS idx_filing_diffs_symbol_date;
CREATE INDEX IF NOT EXISTS idx_filing_diffs_symbol_date
    ON edgar_filing_text_diffs(symbol, filing_date DESC, priority_score DESC, form ASC, item_code ASC);

PRAGMA user_version = 3;
