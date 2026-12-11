-- Separate SQLite entity caching (`tickers` FK parent rows) from active watchlist membership.
-- watched_at IS NULL     => cached entity metadata only (ad-hoc analyze/sync/diff or internal sentinels).
-- watched_at IS NOT NULL => ISO-8601 UTC enrollment timestamp for active watchlist members.

ALTER TABLE tickers ADD COLUMN watched_at TEXT;

-- Preserve valid existing watchlist rows using their original added_at timestamp.
-- Leave internal sentinels (__MACRO__) and unconfirmed ghost rows (no SEC CIK and company
-- name fell back to the raw symbol, e.g. delisted/failed ad-hoc lookups like EA) unwatched.
UPDATE tickers
SET watched_at = strftime('%Y-%m-%dT%H:%M:%SZ', added_at, 'unixepoch')
WHERE symbol NOT LIKE '\_\_%' ESCAPE '\'
  AND NOT (cik IS NULL AND upper(trim(name)) = upper(trim(symbol)));

CREATE INDEX IF NOT EXISTS idx_tickers_watched_at
    ON tickers(watched_at) WHERE watched_at IS NOT NULL;

PRAGMA user_version = 4;
