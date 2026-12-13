CREATE TABLE IF NOT EXISTS snapshots (
    id INTEGER NOT NULL PRIMARY KEY,
    level INTEGER NOT NULL CHECK (level >= 0),
    ts CHARACTER(20) NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    state CHARACTER(1) NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS snapshots_ts_index ON snapshots (ts);
