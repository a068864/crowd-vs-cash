CREATE INDEX IF NOT EXISTS idx_eps_snapshots_captured_date
    ON eps_estimate_snapshots(captured_date);
CREATE INDEX IF NOT EXISTS idx_insider_symbol_trade_usd
    ON insider_transactions(symbol, trade_date DESC, usd_value DESC);
DROP INDEX IF EXISTS idx_insider_symbol_date;

PRAGMA user_version = 7;
