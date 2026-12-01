CREATE TABLE import_external_ids (
 source TEXT NOT NULL, external_id TEXT NOT NULL, event_id TEXT NOT NULL REFERENCES events(id),
 PRIMARY KEY(source,external_id)
) STRICT;
INSERT INTO schema_migrations(version) VALUES(7);
PRAGMA user_version=7;
