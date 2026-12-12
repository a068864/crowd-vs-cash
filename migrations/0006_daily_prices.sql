CREATE TABLE IF NOT EXISTS equity_daily_prices (
    symbol TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    trade_date TEXT NOT NULL,
    close_usd REAL NOT NULL,
    adj_close_usd REAL,
    source TEXT NOT NULL DEFAULT 'yahoo',
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (symbol, trade_date)
) STRICT;

CREATE INDEX IF NOT EXISTS idx_equity_daily_prices_sym_date
    ON equity_daily_prices (symbol, trade_date DESC);

PRAGMA user_version = 6;
