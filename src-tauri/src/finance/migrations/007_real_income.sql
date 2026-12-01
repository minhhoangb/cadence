CREATE TABLE real_income_profiles (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    effective_month TEXT NOT NULL,
    payload TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE INDEX real_income_profile_effective ON real_income_profiles(effective_month,sequence);
CREATE TRIGGER real_income_profiles_no_update BEFORE UPDATE ON real_income_profiles BEGIN SELECT RAISE(ABORT,'Wage profile history is append-only'); END;
CREATE TRIGGER real_income_profiles_no_delete BEFORE DELETE ON real_income_profiles BEGIN SELECT RAISE(ABORT,'Wage profile history is append-only'); END;
CREATE TABLE real_income_costs (
    id TEXT PRIMARY KEY,
    month TEXT NOT NULL,
    item_key TEXT NOT NULL,
    payload TEXT NOT NULL,
    UNIQUE(month,item_key)
) STRICT;
CREATE TABLE real_income_reviews (
    id TEXT PRIMARY KEY,
    payload TEXT NOT NULL
) STRICT;
CREATE TABLE real_income_line_successors (
    old_line_id TEXT NOT NULL REFERENCES expense_lines(id),
    new_line_id TEXT NOT NULL UNIQUE REFERENCES expense_lines(id),
    PRIMARY KEY(old_line_id,new_line_id)
) STRICT;
CREATE TRIGGER real_income_line_successors_no_update BEFORE UPDATE ON real_income_line_successors BEGIN SELECT RAISE(ABORT,'Split lineage is append-only'); END;
CREATE TRIGGER real_income_line_successors_no_delete BEFORE DELETE ON real_income_line_successors BEGIN SELECT RAISE(ABORT,'Split lineage is append-only'); END;
