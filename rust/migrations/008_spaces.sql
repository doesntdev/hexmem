-- SQL holds the projection manifest only. Embedding bytes never enter a SQL row.
CREATE TABLE spaces (
  scope TEXT NOT NULL, generation TEXT NOT NULL, spec TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('active','building','retired')),
  PRIMARY KEY(scope,generation)
);
CREATE UNIQUE INDEX one_active ON spaces(scope) WHERE status='active';
CREATE UNIQUE INDEX one_staging ON spaces(scope) WHERE status='building';
CREATE TABLE vector_records (
  scope TEXT NOT NULL, generation TEXT NOT NULL, id TEXT NOT NULL, revision INTEGER NOT NULL,
  blob_id TEXT NOT NULL, digest TEXT NOT NULL, PRIMARY KEY(scope,generation,id),
  FOREIGN KEY(scope,generation) REFERENCES spaces(scope,generation),
  FOREIGN KEY(scope,id,revision) REFERENCES revisions(scope,id,revision)
);
CREATE INDEX vector_by_memory ON vector_records(scope,id);
