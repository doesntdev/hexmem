-- One immutable event per scoped writer key. Publish a validated derived batch in one update.
CREATE TABLE source_events (
 scope TEXT NOT NULL,id TEXT NOT NULL,actor TEXT NOT NULL,request_key TEXT NOT NULL,
 origin TEXT NOT NULL,body BLOB NOT NULL,digest TEXT NOT NULL,recorded_at INTEGER NOT NULL,
 state TEXT NOT NULL DEFAULT 'pending',claim TEXT,extractor TEXT,summarizer TEXT,
 proposals TEXT NOT NULL DEFAULT '[]',summary TEXT,
 PRIMARY KEY(scope,id),UNIQUE(scope,actor,request_key)
);
