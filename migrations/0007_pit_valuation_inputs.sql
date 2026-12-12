ALTER TABLE sec_xbrl_quarters ADD COLUMN first_filed_date TEXT;
ALTER TABLE equity_daily_prices ADD COLUMN split_factor REAL NOT NULL DEFAULT 1.0 CHECK (split_factor > 0.0);

PRAGMA user_version = 7;
