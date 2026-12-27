ALTER TABLE revisions ADD COLUMN basis TEXT NOT NULL DEFAULT 'asserted'
 CHECK(basis IN ('asserted','observed','inferred'));
UPDATE revisions SET basis='inferred' WHERE revision=1 AND EXISTS
 (SELECT 1 FROM accepted a WHERE a.scope=revisions.scope AND a.memory=revisions.id);
-- Preserve old assertions verbatim. Retrieval requires an observed target before
-- treating a link as a verification rather than supporting evidence.
