ALTER TABLE cftc_cot_reports ADD COLUMN report_type TEXT;
ALTER TABLE cftc_cot_reports ADD COLUMN fast_money_long REAL;
ALTER TABLE cftc_cot_reports ADD COLUMN fast_money_short REAL;
ALTER TABLE cftc_cot_reports ADD COLUMN fast_money_net REAL;
ALTER TABLE cftc_cot_reports ADD COLUMN slow_money_long REAL;
ALTER TABLE cftc_cot_reports ADD COLUMN slow_money_short REAL;
ALTER TABLE cftc_cot_reports ADD COLUMN slow_money_net REAL;

-- Normalize any legacy WTREGEN observations stored in raw FRED millions into USD billions.
UPDATE macro_series_observations
SET value = value / 1000.0
WHERE series_id = 'WTREGEN' AND value > 10000.0;

PRAGMA user_version = 6;
