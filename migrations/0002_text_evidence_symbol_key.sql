BEGIN IMMEDIATE;

CREATE TABLE text_evidence_v2 (
    id              TEXT NOT NULL,
    symbol          TEXT NOT NULL REFERENCES tickers(symbol) ON DELETE CASCADE,
    source          TEXT NOT NULL,
    published_at    INTEGER NOT NULL,
    title_or_text   TEXT NOT NULL,
    url             TEXT,
    PRIMARY KEY (symbol, id)
) STRICT;

INSERT INTO text_evidence_v2 (id, symbol, source, published_at, title_or_text, url)
SELECT id, symbol, source, published_at, title_or_text, url FROM text_evidence;

DROP TABLE text_evidence;
ALTER TABLE text_evidence_v2 RENAME TO text_evidence;
CREATE INDEX idx_evidence_symbol_time ON text_evidence(symbol, published_at DESC);

PRAGMA user_version = 2;
COMMIT;
