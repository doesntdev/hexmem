-- No complete corpus anti-join on ordinary lexical and vector queries.
CREATE TABLE projection_gaps(
 scope TEXT NOT NULL,id TEXT NOT NULL,revision INTEGER NOT NULL,PRIMARY KEY(scope,id)
);
INSERT INTO projection_gaps(scope,id,revision)
 SELECT h.scope,h.id,h.revision FROM heads h
 WHERE NOT EXISTS (SELECT 1 FROM vector_records v JOIN spaces s
 ON s.scope=v.scope AND s.generation=v.generation AND s.status='active'
 WHERE v.scope=h.scope AND v.id=h.id AND v.revision=h.revision);
