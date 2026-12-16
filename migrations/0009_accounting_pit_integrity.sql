-- Migration 0009: Gross repurchased shares, commercial paper separation, and Item 2.03 distress indicator.
ALTER TABLE sec_xbrl_quarters ADD COLUMN repurchased_shares REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN commercial_paper_usd REAL;
ALTER TABLE sec_acute_events ADD COLUMN obligation_distress_indicator INTEGER;

PRAGMA user_version = 9;
