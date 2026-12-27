ALTER TABLE heads ADD COLUMN cool_at INTEGER;
ALTER TABLE heads ADD COLUMN expire_at INTEGER;
CREATE VIEW live_heads AS SELECT scope,id,revision,
  CASE WHEN cool_at IS NOT NULL AND cool_at<=unixepoch('now') THEN 1 ELSE 0 END AS cooling
  FROM heads WHERE expire_at IS NULL OR expire_at>unixepoch('now');
CREATE TABLE tombstones (
  scope TEXT NOT NULL, id TEXT NOT NULL, revision INTEGER NOT NULL, withdrawn INTEGER NOT NULL,
  retained INTEGER NOT NULL, PRIMARY KEY(scope,id)
);
CREATE TABLE withdrawn_keys(scope TEXT NOT NULL,kind TEXT NOT NULL,fingerprint TEXT NOT NULL,PRIMARY KEY(scope,kind,fingerprint));
CREATE TABLE vector_files(scope TEXT NOT NULL,id TEXT NOT NULL,blob_id TEXT NOT NULL,PRIMARY KEY(scope,id,blob_id));
INSERT INTO vector_files(scope,id,blob_id) SELECT scope,id,blob_id FROM vector_records;
CREATE TABLE purge_files(scope TEXT NOT NULL,id TEXT NOT NULL,blob_id TEXT NOT NULL,PRIMARY KEY(scope,id,blob_id));
