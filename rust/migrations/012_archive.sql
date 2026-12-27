-- Source revision zero is a captured event (never an accepted revision).
CREATE TABLE archive_blocks(
 scope TEXT NOT NULL,id TEXT NOT NULL,revision INTEGER NOT NULL,compressed BLOB NOT NULL,
 original_bytes INTEGER NOT NULL,checksum TEXT NOT NULL,
 PRIMARY KEY(scope,id,revision)
);
