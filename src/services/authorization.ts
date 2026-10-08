import type { FastifyReply, FastifyRequest } from 'fastify';
import { query } from '../db/connection.js';
import { getAuth } from './auth.js';
import type { AuthContext } from '../types/index.js';
import { MEMORY_NODE_TABLES as NODE_TABLES } from './memory-nodes.js';

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

interface RoutePolicy {
    permission: 'read' | 'write';
    scope?: 'query' | 'body';
    resource?: string;
    agent?: boolean;
    globalAdmin?: boolean;
    graph?: boolean;
}

// A new API route has no access until its policy is explicitly declared here.
const POLICIES = new Map<string, RoutePolicy>();
function policy(method: string, path: string, value: RoutePolicy): void {
    POLICIES.set(`${method} /api/v1/${path}`, value);
    if (method === 'GET') POLICIES.set(`HEAD /api/v1/${path}`, value);
}
for (const table of ['facts', 'decisions', 'tasks', 'events', 'projects', 'sessions']) {
    policy('GET', table, { permission: 'read', scope: 'query' });
    policy('POST', table, { permission: 'write', scope: 'body' });
    policy('GET', `${table}/:id`, { permission: 'read', resource: table });
}
for (const table of ['facts', 'tasks', 'projects']) {
    policy('PUT', `${table}/:id`, { permission: 'write', resource: table });
}
for (const table of ['facts', 'decisions', 'tasks', 'events', 'projects']) {
    policy('DELETE', `${table}/:id`, { permission: 'write', resource: table });
}
policy('POST', 'agents', { permission: 'write', globalAdmin: true });
policy('GET', 'agents', { permission: 'read', scope: 'query' });
policy('GET', 'agents/:id', { permission: 'read', agent: true });
policy('PATCH', 'agents/:id', { permission: 'write', agent: true });
policy('PATCH', 'agents/:id/core-memory', { permission: 'write', agent: true });
policy('POST', 'sessions/:id/messages', { permission: 'write', resource: 'sessions' });
policy('GET', 'sessions/:id/messages', { permission: 'read', resource: 'sessions' });
policy('POST', 'sessions/:id/end', { permission: 'write', resource: 'sessions' });
policy('POST', 'recall', { permission: 'read', scope: 'body' });
policy('POST', 'search', { permission: 'read', scope: 'body' });
policy('GET', 'edges', { permission: 'read', scope: 'query' });
policy('POST', 'edges', { permission: 'write', scope: 'body' });
policy('DELETE', 'edges/:id', { permission: 'write', resource: 'memory_edges' });
policy('GET', 'edges/graph/:type/:id', { permission: 'read', scope: 'query', graph: true });
policy('GET', 'decay/status', { permission: 'read', scope: 'query' });
policy('POST', 'decay/sweep', { permission: 'write', scope: 'body' });
policy('GET', 'analytics/queries', { permission: 'read', scope: 'query' });
// Credential delegation is deliberately global-admin-only, independent of data scope.
policy('GET', 'keys', { permission: 'read', scope: 'query', globalAdmin: true });
policy('POST', 'keys', { permission: 'write', globalAdmin: true });
policy('DELETE', 'keys/:id', { permission: 'write', resource: 'api_keys', globalAdmin: true });

class AccessError extends Error {
    constructor(readonly statusCode: number, message: string) { super(message); }
}

function object(value: unknown): Record<string, unknown> | undefined {
    if (value === undefined || value === null) return undefined;
    if (typeof value !== 'object' || Array.isArray(value)) {
        throw new AccessError(400, 'Request data must be an object');
    }
    return value as Record<string, unknown>;
}

function uuid(value: unknown): string {
    if (typeof value !== 'string' || !UUID.test(value)) {
        throw new AccessError(400, 'Invalid resource identifier');
    }
    return value;
}

function sameAgent(a: string, b: string): boolean {
    return a.toLowerCase() === b.toLowerCase();
}

/** Scope is derived from the key. Caller input can narrow it, never widen it. */
function applyScope(auth: AuthContext, fields: Record<string, unknown>): string | undefined {
    const supplied = fields.agent_id;
    const selected = supplied === undefined || supplied === null ? undefined : uuid(supplied);
    if (auth.agentId !== null) {
        if (selected && !sameAgent(selected, auth.agentId)) {
            throw new AccessError(403, 'Agent scope is not permitted');
        }
        fields.agent_id = auth.agentId;
        return auth.agentId;
    }
    return selected;
}

async function owner(table: string, id: unknown): Promise<string | null> {
    const { rows } = await query<{ agent_id: string | null }>(
        `SELECT agent_id FROM ${table} WHERE id = $1`, [uuid(id)],
    );
    if (rows.length === 0) throw new AccessError(404, 'Resource not found');
    return rows[0].agent_id;
}

function assertOwner(auth: AuthContext, agentId: string | null, selected?: string): void {
    if ((auth.agentId !== null && (agentId === null || !sameAgent(agentId, auth.agentId))) ||
        (selected && (agentId === null || !sameAgent(agentId, selected)))) {
        throw new AccessError(404, 'Resource not found');
    }
}

async function assertRelated(table: string, id: unknown, agentId: string): Promise<void> {
    const relatedOwner = await owner(table, id);
    if (relatedOwner === null || !sameAgent(relatedOwner, agentId)) {
        throw new AccessError(404, 'Related resource not found');
    }
}

/** Enforce the matched route policy before handlers, inference and side effects. */
export async function authorizeApiRequest(request: FastifyRequest, reply: FastifyReply): Promise<void> {
    const route = request.routeOptions.url;
    if (!route?.startsWith('/api/')) return;
    try {
        const auth = getAuth(request);
        if (!auth) throw new AccessError(401, 'Authentication required');
        const access = POLICIES.get(`${request.method} ${route}`);
        if (!access) throw new AccessError(403, 'No access policy for this route');
        if (!auth.permissions.includes('admin') && !auth.permissions.includes(access.permission)) {
            throw new AccessError(403, `Permission required: ${access.permission}`);
        }
        if (access.globalAdmin && (auth.agentId !== null || !auth.permissions.includes('admin'))) {
            throw new AccessError(403, 'Global administrator permission required');
        }

        const params = object(request.params) || {};
        const body = object(request.body);
        const filters = object(request.query) || {};
        let selected: string | undefined;
        if (access.scope) {
            const fields = access.scope === 'body' ? body : filters;
            if (fields) selected = applyScope(auth, fields);
        }
        if (access.agent) {
            const id = params.id;
            if (typeof id !== 'string') throw new AccessError(400, 'Invalid agent identifier');
            const { rows } = await query<{ id: string }>(
                UUID.test(id) ? 'SELECT id FROM agents WHERE id = $1' : 'SELECT id FROM agents WHERE slug = $1', [id],
            );
            if (rows.length === 0) throw new AccessError(404, 'Agent not found');
            assertOwner(auth, rows[0].id);
        }
        if (access.resource) assertOwner(auth, await owner(access.resource, params.id));
        if (access.graph) {
            const type = params.type;
            if (typeof type !== 'string' || !Object.hasOwn(NODE_TABLES, type)) {
                throw new AccessError(400, 'Invalid graph node type');
            }
            const nodeOwner = await owner(NODE_TABLES[type], params.id);
            assertOwner(auth, nodeOwner, selected);
            filters.agent_id = nodeOwner;
        }
        if (request.method === 'POST' && body && selected) {
            if (route === '/api/v1/tasks' && body.project_id) {
                await assertRelated('projects', body.project_id, selected);
            }
            if (route === '/api/v1/decisions' && body.session_id) {
                await assertRelated('sessions', body.session_id, selected);
            }
            if (route === '/api/v1/edges') {
                for (const end of ['source', 'target']) {
                    const type = body[`${end}_type`];
                    const id = body[`${end}_id`];
                    if (type === undefined || id === undefined) continue; // Handler reports missing required fields.
                    if (typeof type !== 'string' || !Object.hasOwn(NODE_TABLES, type)) {
                        throw new AccessError(400, 'Invalid graph node type');
                    }
                    await assertRelated(NODE_TABLES[type], id, selected);
                }
            }
        }
        if (route === '/api/v1/decay/sweep' && !selected && !access.globalAdmin) {
            if (auth.agentId !== null || !auth.permissions.includes('admin')) {
                throw new AccessError(403, 'Global administrator permission required for an unscoped sweep');
            }
        }
    } catch (error) {
        if (!(error instanceof AccessError)) throw error;
        reply.code(error.statusCode).send({ error: error.message });
    }
}
