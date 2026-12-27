CREATE INDEX revision_timeline ON revisions(scope,id,recorded_at, effective_from);
-- One monotonic commit clock, including across owner restarts.
CREATE TABLE revision_clock (singleton INTEGER PRIMARY KEY CHECK(singleton=1), tick INTEGER NOT NULL);
INSERT INTO revision_clock(singleton,tick) SELECT 1,coalesce(max(recorded_at),0) FROM revisions;
