CREATE TABLE debts (
 id TEXT PRIMARY KEY, payload TEXT NOT NULL, opening_event_id TEXT NOT NULL UNIQUE REFERENCES events(id)
) STRICT;
CREATE TABLE debt_terms (
 sequence INTEGER PRIMARY KEY AUTOINCREMENT, debt_id TEXT NOT NULL REFERENCES debts(id),
 effective_date TEXT NOT NULL, payload TEXT NOT NULL, reason TEXT NOT NULL,
 created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE INDEX debt_terms_debt ON debt_terms(debt_id,effective_date,sequence);
CREATE TABLE debt_payments (
 event_id TEXT PRIMARY KEY REFERENCES events(id), debt_id TEXT NOT NULL REFERENCES debts(id), payload TEXT NOT NULL
) STRICT;
CREATE INDEX debt_payments_debt ON debt_payments(debt_id);
CREATE TRIGGER debt_terms_no_update BEFORE UPDATE ON debt_terms BEGIN SELECT RAISE(ABORT,'Debt terms are append-only'); END;
CREATE TRIGGER debt_terms_no_delete BEFORE DELETE ON debt_terms BEGIN SELECT RAISE(ABORT,'Debt terms are append-only'); END;
CREATE TRIGGER debt_payments_no_update BEFORE UPDATE ON debt_payments BEGIN SELECT RAISE(ABORT,'Debt payments are append-only'); END;
CREATE TRIGGER debt_payments_no_delete BEFORE DELETE ON debt_payments BEGIN SELECT RAISE(ABORT,'Debt payments are append-only'); END;
INSERT INTO schema_migrations(version) VALUES(6);
PRAGMA user_version=6;
