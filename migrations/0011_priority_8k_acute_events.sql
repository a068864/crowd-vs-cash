-- Migration 0011: Add priority 8-K items 1.03, 1.05, and 2.06 to sec_acute_events CHECK constraint.
CREATE TABLE sec_acute_events_v11 (
    symbol                        TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    accession_no                  TEXT NOT NULL,
    event_kind                    TEXT NOT NULL CHECK (
        event_kind IN (
            'item_1_01_material_agreement',
            'item_1_02_termination_agreement',
            'item_1_03_bankruptcy_receivership',
            'item_1_05_cybersecurity_incident',
            'item_2_03_direct_financial_obligation',
            'item_2_04_triggering_event_acceleration',
            'item_2_06_material_impairments',
            'item_4_01_auditor_change',
            'item_4_02_non_reliance_restatement',
            'item_5_02_officer_director_change',
            'late_filing_nt_10k',
            'late_filing_nt_10q',
            'form_144_planned_sale',
            'ownership_sc_13d',
            'ownership_sc_13g'
        )
    ),
    form                          TEXT NOT NULL,
    item_code                     TEXT,
    filing_date                   TEXT NOT NULL,
    acceptance_datetime           TEXT,
    updated_at                    INTEGER NOT NULL,
    seller_cik                    TEXT,
    seller_name                   TEXT,
    seller_relationship           TEXT,
    planned_shares                REAL,
    planned_value_usd             REAL,
    approx_sale_date              TEXT,
    plan_10b5_1_adoption_date     TEXT,
    is_10b5_1                     INTEGER CHECK (is_10b5_1 IS NULL OR is_10b5_1 IN (0, 1)),
    xml_parsed                    INTEGER NOT NULL DEFAULT 0 CHECK (xml_parsed IN (0, 1)),
    obligation_principal_usd      REAL,
    obligation_distress_indicator INTEGER,
    PRIMARY KEY (symbol, accession_no, event_kind)
) STRICT;

INSERT INTO sec_acute_events_v11 (
    symbol, accession_no, event_kind, form, item_code,
    filing_date, acceptance_datetime, updated_at,
    seller_cik, seller_name, seller_relationship,
    planned_shares, planned_value_usd, approx_sale_date,
    plan_10b5_1_adoption_date, is_10b5_1, xml_parsed,
    obligation_principal_usd, obligation_distress_indicator
)
SELECT
    symbol, accession_no, event_kind, form, item_code,
    filing_date, acceptance_datetime, updated_at,
    seller_cik, seller_name, seller_relationship,
    planned_shares, planned_value_usd, approx_sale_date,
    plan_10b5_1_adoption_date, is_10b5_1, xml_parsed,
    obligation_principal_usd, obligation_distress_indicator
FROM sec_acute_events;

DROP TABLE sec_acute_events;
ALTER TABLE sec_acute_events_v11 RENAME TO sec_acute_events;
CREATE INDEX IF NOT EXISTS idx_sec_acute_events_symbol_date
    ON sec_acute_events(symbol, filing_date DESC, event_kind ASC);

PRAGMA user_version = 11;
