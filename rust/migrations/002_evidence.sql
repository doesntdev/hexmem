-- Citation offsets are half-open UTF-8 byte ranges in this revision's original source.
CREATE TABLE evidence (
  scope TEXT NOT NULL, id TEXT NOT NULL, revision INTEGER NOT NULL,
  relation TEXT NOT NULL CHECK(relation='motivated_by'),
  start_byte INTEGER NOT NULL CHECK(start_byte >= 0),
  end_byte INTEGER NOT NULL CHECK(end_byte > start_byte),
  PRIMARY KEY(scope,id,revision),
  FOREIGN KEY(scope,id,revision) REFERENCES sources(scope,id,revision)
);
