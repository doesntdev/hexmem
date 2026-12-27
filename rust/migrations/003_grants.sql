CREATE TABLE grants (
  scope TEXT NOT NULL, principal TEXT NOT NULL, rights INTEGER NOT NULL,
  generation INTEGER NOT NULL, PRIMARY KEY(scope,principal)
);
