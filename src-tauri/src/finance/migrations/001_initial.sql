CREATE TABLE schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;
CREATE TABLE finance_meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    database_epoch TEXT NOT NULL CHECK (length(database_epoch) = 64),
    finance_revision INTEGER NOT NULL CHECK (finance_revision BETWEEN 0 AND 9007199254740991),
    market_revision INTEGER NOT NULL CHECK (market_revision BETWEEN 0 AND 9007199254740991)
) STRICT;
CREATE TABLE finance_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    display_name TEXT NOT NULL DEFAULT '' CHECK (length(display_name) <= 200)
) STRICT;
CREATE TABLE request_results (
    request_id TEXT NOT NULL CHECK (length(request_id) BETWEEN 1 AND 128),
    database_epoch TEXT NOT NULL,
    payload TEXT NOT NULL,
    response TEXT NOT NULL,
    committed_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (database_epoch, request_id)
) STRICT;
INSERT INTO finance_settings (id) VALUES (1);
INSERT INTO schema_migrations (version) VALUES (1);
PRAGMA user_version = 1;
