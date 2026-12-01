CREATE TABLE assets (
 id TEXT PRIMARY KEY, payload TEXT NOT NULL, archived INTEGER NOT NULL DEFAULT 0 CHECK(archived IN (0,1))
) STRICT;
CREATE TABLE asset_events (
 event_id TEXT PRIMARY KEY REFERENCES events(id), asset_id TEXT NOT NULL REFERENCES assets(id),
 order_sequence INTEGER NOT NULL, payload TEXT NOT NULL
) STRICT;
CREATE INDEX asset_events_asset ON asset_events(asset_id,order_sequence);
CREATE TABLE asset_values (
 sequence INTEGER PRIMARY KEY AUTOINCREMENT, asset_id TEXT NOT NULL REFERENCES assets(id),
 business_date TEXT NOT NULL, payload TEXT NOT NULL,
 created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE TABLE valuation_snapshots (
 sequence INTEGER PRIMARY KEY AUTOINCREMENT, finance_revision INTEGER NOT NULL, market_revision INTEGER NOT NULL,
 business_date TEXT NOT NULL, payload TEXT NOT NULL,
 created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE TRIGGER asset_events_no_update BEFORE UPDATE ON asset_events BEGIN SELECT RAISE(ABORT,'Asset journal is append-only'); END;
CREATE TRIGGER asset_events_no_delete BEFORE DELETE ON asset_events BEGIN SELECT RAISE(ABORT,'Asset journal is append-only'); END;
CREATE TRIGGER asset_values_no_update BEFORE UPDATE ON asset_values BEGIN SELECT RAISE(ABORT,'Quote evidence is append-only'); END;
CREATE TRIGGER asset_values_no_delete BEFORE DELETE ON asset_values BEGIN SELECT RAISE(ABORT,'Quote evidence is append-only'); END;
CREATE TRIGGER valuation_no_update BEFORE UPDATE ON valuation_snapshots BEGIN SELECT RAISE(ABORT,'Valuation versions are append-only'); END;
CREATE TRIGGER valuation_no_delete BEFORE DELETE ON valuation_snapshots BEGIN SELECT RAISE(ABORT,'Valuation versions are append-only'); END;
INSERT INTO schema_migrations(version) VALUES(5);
PRAGMA user_version=5;
