CREATE TABLE edges (
  scope TEXT NOT NULL, subject TEXT NOT NULL, subject_rev INTEGER NOT NULL,
  relation TEXT NOT NULL, object_id TEXT NOT NULL, object_rev INTEGER NOT NULL,
  author TEXT NOT NULL, recorded_at INTEGER NOT NULL,
  PRIMARY KEY(scope,subject,subject_rev,relation,object_id,object_rev),
  FOREIGN KEY(scope,subject,subject_rev) REFERENCES revisions(scope,id,revision),
  FOREIGN KEY(scope,object_id,object_rev) REFERENCES revisions(scope,id,revision)
);
CREATE INDEX edges_incoming ON edges(scope,object_id,object_rev,relation);
