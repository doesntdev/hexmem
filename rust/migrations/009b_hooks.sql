CREATE TABLE capture_policy (
  scope TEXT NOT NULL, actor TEXT NOT NULL, enabled INTEGER NOT NULL CHECK(enabled IN (0,1)),
  PRIMARY KEY(scope,actor)
);
CREATE TABLE accepted (
  scope TEXT NOT NULL, event TEXT NOT NULL, slot INTEGER NOT NULL, memory TEXT NOT NULL,
  fingerprint TEXT NOT NULL, PRIMARY KEY(scope,event,slot), UNIQUE(scope,memory),
  FOREIGN KEY(scope,event) REFERENCES source_events(scope,id)
);
