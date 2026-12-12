-- Migration 0005: XBRL basic shares, tax/pretax inputs for effective-tax ROIC,
-- and Form 144 XML seller/10b5-1 metadata on sec_acute_events.

ALTER TABLE sec_xbrl_quarters ADD COLUMN basic_shares REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN tax_expense_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN pretax_income_usd REAL;

ALTER TABLE sec_acute_events ADD COLUMN seller_cik TEXT;
ALTER TABLE sec_acute_events ADD COLUMN seller_name TEXT;
ALTER TABLE sec_acute_events ADD COLUMN seller_relationship TEXT;
ALTER TABLE sec_acute_events ADD COLUMN planned_shares REAL;
ALTER TABLE sec_acute_events ADD COLUMN planned_value_usd REAL;
ALTER TABLE sec_acute_events ADD COLUMN approx_sale_date TEXT;
ALTER TABLE sec_acute_events ADD COLUMN plan_10b5_1_adoption_date TEXT;
ALTER TABLE sec_acute_events ADD COLUMN is_10b5_1 INTEGER CHECK (is_10b5_1 IS NULL OR is_10b5_1 IN (0, 1));
ALTER TABLE sec_acute_events ADD COLUMN xml_parsed INTEGER NOT NULL DEFAULT 0 CHECK (xml_parsed IN (0, 1));

PRAGMA user_version = 5;
