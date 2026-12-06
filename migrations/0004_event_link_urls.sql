BEGIN IMMEDIATE;

ALTER TABLE ticker_event_links ADD COLUMN url TEXT;

PRAGMA user_version = 4;
COMMIT;
