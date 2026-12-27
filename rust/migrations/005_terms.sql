-- Current revisions only. Delete old postings and replace in the same transaction as the head.
CREATE TABLE terms (
  scope TEXT NOT NULL, term TEXT NOT NULL, id TEXT NOT NULL, revision INTEGER NOT NULL,
  PRIMARY KEY(scope,term,id)
);
CREATE INDEX terms_by_id ON terms(scope,id);
CREATE TABLE aliases (
  scope TEXT NOT NULL, alias TEXT NOT NULL, id TEXT NOT NULL, revision INTEGER NOT NULL,
  PRIMARY KEY(scope,alias,id)
);
CREATE INDEX aliases_by_id ON aliases(scope,id);
CREATE TABLE scope_clock(scope TEXT PRIMARY KEY, generation INTEGER NOT NULL);
