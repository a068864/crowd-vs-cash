-- Migration 0008: Parsed dollar obligation/facility principal on 8-K Item 2.03 acute events.
ALTER TABLE sec_acute_events ADD COLUMN obligation_principal_usd REAL;

PRAGMA user_version = 8;
