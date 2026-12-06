BEGIN IMMEDIATE;

CREATE TABLE macro_series_observations (
    series_id TEXT NOT NULL,
    observation_date TEXT NOT NULL,
    value REAL NOT NULL,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (series_id, observation_date)
) STRICT;

PRAGMA user_version = 5;
COMMIT;
