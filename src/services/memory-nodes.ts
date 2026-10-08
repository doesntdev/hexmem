/** Canonical typed-node tables used by authorization and relationship reads. */
export const MEMORY_NODE_TABLES: Readonly<Record<string, string>> = Object.freeze({
    fact: 'facts', decision: 'decisions', task: 'tasks', event: 'events',
    session: 'sessions', project: 'projects',
});

/** Reject legacy/dangling relationships before sorting, paging or hydration.
 * Identifiers come exclusively from the fixed table map, never from a request.
 */
export const OWNED_EDGE_SQL = (['source', 'target'] as const).map(end => `(
    ${Object.entries(MEMORY_NODE_TABLES).map(([type, table]) => `(
        memory_edges.${end}_type = '${type}' AND EXISTS (
            SELECT 1 FROM ${table} AS node
            WHERE node.id = memory_edges.${end}_id AND node.agent_id = memory_edges.agent_id
        )
    )`).join(' OR ')}
)`).join(' AND ');
