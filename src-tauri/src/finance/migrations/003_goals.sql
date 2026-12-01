ALTER TABLE finance_settings ADD COLUMN birth_year INTEGER;
ALTER TABLE finance_settings ADD COLUMN manual_usd_vnd TEXT;
CREATE TABLE goal_versions (
    version INTEGER PRIMARY KEY AUTOINCREMENT,
    baseline_date TEXT NOT NULL, goal TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE INDEX goals_effective ON goal_versions(baseline_date,version);
CREATE TRIGGER goals_no_update BEFORE UPDATE ON goal_versions BEGIN SELECT RAISE(ABORT,'Goal history is append-only'); END;
CREATE TRIGGER goals_no_delete BEFORE DELETE ON goal_versions BEGIN SELECT RAISE(ABORT,'Goal history is append-only'); END;
CREATE TABLE finance_onboarding (
    id INTEGER PRIMARY KEY CHECK(id=1), step INTEGER NOT NULL CHECK(step BETWEEN 0 AND 4),
    status TEXT NOT NULL CHECK(status IN ('new','in_progress','skipped','completed')),
    draft TEXT NOT NULL
) STRICT;
INSERT INTO finance_onboarding VALUES(1,0,'new','{}');
INSERT INTO schema_migrations(version) VALUES(3);
PRAGMA user_version=3;
