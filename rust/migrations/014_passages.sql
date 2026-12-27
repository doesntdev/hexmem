-- Only explicitly submitted decision sources participate, never entire capture events.
CREATE TABLE passage_catalog(
 scope TEXT NOT NULL,id TEXT NOT NULL,revision INTEGER NOT NULL,truncated INTEGER NOT NULL,
 PRIMARY KEY(scope,id,revision),FOREIGN KEY(scope,id,revision) REFERENCES sources(scope,id,revision)
);
CREATE INDEX partial_passage ON passage_catalog(scope,truncated,id,revision);
CREATE TABLE passage_terms(
 scope TEXT NOT NULL,term TEXT NOT NULL,id TEXT NOT NULL,revision INTEGER NOT NULL,
 first_byte INTEGER NOT NULL,last_byte INTEGER NOT NULL,
 PRIMARY KEY(scope,term,id,revision,first_byte)
);
CREATE INDEX passage_address ON passage_terms(scope,id,revision,first_byte,last_byte);
