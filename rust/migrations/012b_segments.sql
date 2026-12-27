ALTER TABLE vector_records ADD COLUMN bucket INTEGER NOT NULL DEFAULT -1;
ALTER TABLE vector_records ADD COLUMN sealed INTEGER NOT NULL DEFAULT 0;
CREATE INDEX projection_route ON vector_records(scope,generation,bucket,sealed,id);
CREATE INDEX projection_layer ON vector_records(scope,generation,sealed,bucket,id);
