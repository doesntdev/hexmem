-- Scope clock protects negative results as well as already-observed graph dependencies.
CREATE INDEX upcoming_expiration ON heads(scope,expire_at);
CREATE INDEX incoming_revision ON edges(scope,object_id,object_rev,subject,subject_rev);
