-- 0010: Enterprise-value components + honest equity P/FCF column name.
-- Adds preferred stock and minority interest instants for the EV formula
-- (all nullable; missing facts never coerce to 0) and renames
-- ev_to_fcf_ttm to equity_p_fcf_ttm: the stored value has always been
-- price / FCF, never enterprise value / FCF.

ALTER TABLE sec_xbrl_quarters ADD COLUMN preferred_stock_usd REAL;
ALTER TABLE sec_xbrl_quarters ADD COLUMN minority_interest_usd REAL;

ALTER TABLE company_valuation_cache RENAME COLUMN ev_to_fcf_ttm TO equity_p_fcf_ttm;

PRAGMA user_version = 10;
