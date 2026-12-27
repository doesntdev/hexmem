CREATE TABLE heads (
  scope TEXT NOT NULL, id TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision > 0),
  PRIMARY KEY(scope,id)
);
CREATE TABLE revisions (
  scope TEXT NOT NULL, id TEXT NOT NULL, revision INTEGER NOT NULL,
  statement TEXT NOT NULL, author TEXT NOT NULL,
  recorded_at INTEGER NOT NULL, effective_from INTEGER NOT NULL,
  PRIMARY KEY(scope,id,revision)
);
CREATE TABLE sources (
  scope TEXT NOT NULL, id TEXT NOT NULL, revision INTEGER NOT NULL,
  origin TEXT NOT NULL, digest TEXT NOT NULL, body BLOB NOT NULL,
  PRIMARY KEY(scope,id,revision),
  FOREIGN KEY(scope,id,revision) REFERENCES revisions(scope,id,revision)
);
CREATE TABLE receipts (
  actor TEXT NOT NULL, scope TEXT NOT NULL, request_key TEXT NOT NULL,
  payload_digest TEXT NOT NULL, id TEXT NOT NULL, revision INTEGER NOT NULL,
  PRIMARY KEY(actor,scope,request_key),
  FOREIGN KEY(scope,id,revision) REFERENCES revisions(scope,id,revision)
);
CREATE TABLE outbox (
  scope TEXT NOT NULL, id TEXT NOT NULL, revision INTEGER NOT NULL,
  state TEXT NOT NULL DEFAULT 'pending', PRIMARY KEY(scope,id,revision),
  FOREIGN KEY(scope,id,revision) REFERENCES revisions(scope,id,revision)
);
