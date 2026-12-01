CREATE TABLE accounts (
    id TEXT PRIMARY KEY, name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 200),
    kind TEXT NOT NULL CHECK(kind IN ('cash','bank','wallet','broker')),
    archived INTEGER NOT NULL DEFAULT 0 CHECK(archived IN (0,1)),
    on_budget INTEGER NOT NULL DEFAULT 1 CHECK(on_budget IN (0,1))
) STRICT;
CREATE TABLE categories (
    id TEXT PRIMARY KEY, name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 200),
    archived INTEGER NOT NULL DEFAULT 0 CHECK(archived IN (0,1)),
    system INTEGER NOT NULL DEFAULT 0 CHECK(system IN (0,1))
) STRICT;
CREATE TABLE events (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE,
    business_date TEXT NOT NULL, kind TEXT NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id), to_account_id TEXT REFERENCES accounts(id),
    amount INTEGER NOT NULL, payload TEXT NOT NULL, search_text TEXT NOT NULL, audit_reason TEXT,
    reversal_of TEXT UNIQUE REFERENCES events(id), replacement_of TEXT REFERENCES events(id),
    refund_line_id TEXT REFERENCES expense_lines(id),
    created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE TABLE postings (
    id INTEGER PRIMARY KEY, event_id TEXT NOT NULL REFERENCES events(id),
    ledger_account TEXT NOT NULL, cash_account_id TEXT REFERENCES accounts(id),
    category_id TEXT REFERENCES categories(id), amount INTEGER NOT NULL
) STRICT;
CREATE TABLE expense_lines (
    id TEXT PRIMARY KEY, event_id TEXT NOT NULL REFERENCES events(id),
    category_id TEXT NOT NULL REFERENCES categories(id), amount INTEGER NOT NULL CHECK(amount > 0)
) STRICT;
CREATE TABLE recurring_rules (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, start_date TEXT NOT NULL,
    frequency TEXT NOT NULL CHECK(frequency IN ('daily','weekly','monthly')),
    interval INTEGER NOT NULL CHECK(interval > 0), entry TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 1 CHECK(active IN (0,1))
) STRICT;
CREATE TABLE recurring_occurrences (
    rule_id TEXT NOT NULL REFERENCES recurring_rules(id), business_date TEXT NOT NULL,
    event_id TEXT NOT NULL UNIQUE REFERENCES events(id), PRIMARY KEY(rule_id,business_date)
) STRICT;
CREATE INDEX events_date ON events(business_date,sequence);
CREATE INDEX events_account ON events(account_id,business_date,sequence);
CREATE INDEX events_destination ON events(to_account_id,business_date,sequence);
CREATE INDEX events_refund ON events(refund_line_id);
CREATE INDEX postings_cash ON postings(cash_account_id,event_id);
CREATE INDEX postings_event ON postings(event_id);
CREATE INDEX postings_category ON postings(category_id,event_id);
CREATE INDEX expense_lines_event ON expense_lines(event_id);
CREATE TRIGGER events_no_update BEFORE UPDATE ON events BEGIN SELECT RAISE(ABORT,'Journal is append-only'); END;
CREATE TRIGGER events_no_delete BEFORE DELETE ON events BEGIN SELECT RAISE(ABORT,'Journal is append-only'); END;
CREATE TRIGGER postings_no_update BEFORE UPDATE ON postings BEGIN SELECT RAISE(ABORT,'Journal is append-only'); END;
CREATE TRIGGER postings_no_delete BEFORE DELETE ON postings BEGIN SELECT RAISE(ABORT,'Journal is append-only'); END;
CREATE TRIGGER lines_no_update BEFORE UPDATE ON expense_lines BEGIN SELECT RAISE(ABORT,'Journal is append-only'); END;
CREATE TRIGGER lines_no_delete BEFORE DELETE ON expense_lines BEGIN SELECT RAISE(ABORT,'Journal is append-only'); END;
INSERT INTO accounts(id,name,kind) VALUES('account-default','Tài Khoản','cash');
INSERT INTO categories(id,name,system) VALUES('category-unknown','Chờ phân loại',1),('category-fees','Fees',1);
INSERT INTO schema_migrations(version) VALUES(2);
PRAGMA user_version=2;
