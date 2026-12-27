CREATE TABLE authorized_exports (
  scope TEXT NOT NULL, digest TEXT NOT NULL, PRIMARY KEY(scope,digest)
);
