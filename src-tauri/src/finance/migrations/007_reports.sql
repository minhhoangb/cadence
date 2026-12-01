CREATE TABLE report_snapshots (
 id TEXT PRIMARY KEY,
 root_id TEXT NOT NULL,
 parent_id TEXT REFERENCES report_snapshots(id),
 version INTEGER NOT NULL CHECK(version>0),
 source_snapshot_key TEXT NOT NULL,
 payload TEXT NOT NULL,
 created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 UNIQUE(root_id,version)
) STRICT;
CREATE INDEX report_snapshots_created ON report_snapshots(created_at,id);
CREATE TRIGGER report_snapshots_no_update BEFORE UPDATE ON report_snapshots BEGIN SELECT RAISE(ABORT,'Published reports are immutable'); END;
CREATE TRIGGER report_snapshots_no_delete BEFORE DELETE ON report_snapshots BEGIN SELECT RAISE(ABORT,'Published reports are immutable'); END;
