import { randomUUID } from 'node:crypto';
import { beforeAll, describe, expect, it } from 'vitest';
import { seedLegacyRows, withLegacyConnection } from './legacy-fixtures.js';

const baseUrl = process.env.HEXMEM_TEST_URL || 'http://localhost:3400';
const adminKey = process.env.HEXMEM_TEST_KEY || 'hexmem_dev_key';

async function request(method: string, path: string, key = adminKey, body?: Record<string, unknown>) {
    const response = await fetch(`${baseUrl}${path}`, {
        method,
        headers: {
            Authorization: `Bearer ${key}`,
            ...(body === undefined ? {} : { 'Content-Type': 'application/json' }),
        },
        body: body === undefined ? undefined : JSON.stringify(body),
        signal: AbortSignal.timeout(10000),
    });
    const text = await response.text();
    return { status: response.status, data: text ? JSON.parse(text) : null };
}

async function snapshot(table: string, id: string, key: string) {
    const result = await request('GET', `/api/v1/${table}?limit=100`, key);
    expect(result.status).toBe(200);
    const data = result.data[table].find((item: { id: string }) => item.id === id);
    expect(data).toBeDefined();
    return data;
}

async function createAgent() {
    const result = await request('POST', '/api/v1/agents', adminKey, {
        slug: `auth-${randomUUID()}`, display_name: 'Authorization regression fixture',
    });
    expect(result.status).toBe(201);
    return result.data as { id: string; slug: string };
}

async function createKey(agentId: string | undefined, permissions: string[]) {
    const result = await request('POST', '/api/v1/keys', adminKey, {
        name: 'Authorization regression credential', agent_id: agentId, permissions,
    });
    expect(result.status).toBe(201);
    return result.data.key as string;
}

describe('Agent-scoped authorization', () => {
    let agent: { id: string; slug: string };
    let other: { id: string; slug: string };
    let readKey: string;
    let writeKey: string;
    let scopedAdminKey: string;
    let writeOnlyKey: string;
    let emptyKey: string;
    const records: Record<string, { own: string; foreign: string }> = {};
    const payloads: Record<string, Record<string, unknown>> = {
        facts: { content: 'Scope boundary calibration evidence' },
        decisions: { title: 'Scope boundary deployment choice', decision: 'Keep one service', rationale: 'Regression fixture' },
        tasks: { title: 'Scope boundary regression work' },
        events: { title: 'Scope boundary observed milestone', event_type: 'milestone' },
        projects: { name: 'Scope boundary fixture project' },
        sessions: { metadata: { source: 'authorization-regression' } },
    };

    beforeAll(async () => {
        agent = await createAgent();
        other = await createAgent();
        readKey = await createKey(agent.id, ['read']);
        writeKey = await createKey(agent.id, ['read', 'write']);
        writeOnlyKey = await createKey(agent.id, ['write']);
        emptyKey = await createKey(agent.id, []);
        scopedAdminKey = await createKey(agent.id, ['admin']);
        for (const [table, fields] of Object.entries(payloads)) {
            const own = await request('POST', `/api/v1/${table}`, adminKey, { ...fields, agent_id: agent.id });
            const foreign = await request('POST', `/api/v1/${table}`, adminKey, { ...fields, agent_id: other.id });
            expect(own.status).toBe(201);
            expect(foreign.status).toBe(201);
            records[table] = { own: own.data.id, foreign: foreign.data.id };
        }
        for (const who of ['own', 'foreign'] as const) {
            const message = await request('POST', `/api/v1/sessions/${records.sessions[who]}/messages`, adminKey, {
                role: 'user', content: `Scope boundary message ${who}`,
            });
            expect(message.status).toBe(201);
        }
        for (const who of ['own', 'foreign'] as const) {
            const edge = await request('POST', '/api/v1/edges', adminKey, {
                agent_id: who === 'own' ? agent.id : other.id,
                source_type: 'fact', source_id: records.facts[who],
                target_type: 'task', target_id: records.tasks[who], relation: 'relates_to',
            });
            expect(edge.status).toBe(201);
            records.edges ??= { own: '', foreign: '' };
            records.edges[who] = edge.data.id;
        }
    }, 30000);

    it('a scoped reader cannot read another agent fact and the owner still can', async () => {
        const denied = await request('GET', `/api/v1/facts/${records.facts.foreign}`, readKey);
        expect(denied.status).toBe(404);
        const own = await request('GET', `/api/v1/facts/${records.facts.own}`, readKey);
        expect(own.status).toBe(200);
        expect(own.data.agent_id).toBe(agent.id);
    });

    it('omitting list scope returns only the credential owner', async () => {
        const result = await request('GET', '/api/v1/facts', readKey);
        expect(result.status).toBe(200);
        expect(result.data.facts).toHaveLength(1);
        expect(result.data.facts[0].id).toBe(records.facts.own);
    });

    it('read-only recall remains allowed for the credential owner', async () => {
        const result = await request('POST', '/api/v1/recall', readKey, {
            query: payloads.facts.content, agent_id: agent.id, types: ['fact'], include_related: false,
        });
        expect(result.status).toBe(200);
        expect(result.data.results.map((item: { id: string }) => item.id)).toContain(records.facts.own);
        expect(result.data.results.map((item: { id: string }) => item.id)).not.toContain(records.facts.foreign);
    });

    it('a read-only key cannot change its own core memory', async () => {
        const denied = await request('PATCH', `/api/v1/agents/${agent.id}/core-memory`, readKey, {
            forbidden_change: true,
        });
        expect(denied.status).toBe(403);
        const readback = await request('GET', `/api/v1/agents/${agent.id}`);
        expect(readback.status).toBe(200);
        expect(readback.data.core_memory).not.toHaveProperty('forbidden_change');
    });

    it.each(Object.keys(payloads))('%s lists cannot omit scope to disclose other agents', async (table) => {
        const result = await request('GET', `/api/v1/${table}`, readKey);
        expect(result.status).toBe(200);
        expect(result.data[table].length).toBeGreaterThan(0);
        expect(result.data[table].every((item: { agent_id: string }) => item.agent_id === agent.id)).toBe(true);
        expect(result.data[table].map((item: { id: string }) => item.id)).not.toContain(records[table].foreign);
    });

    it.each(Object.keys(payloads))('%s rejects an explicit foreign list scope', async (table) => {
        const result = await request('GET', `/api/v1/${table}?agent_id=${other.id}`, readKey);
        expect(result.status).toBe(403);
    });

    it.each(Object.keys(payloads))('%s rejects reading a foreign resource by ID', async (table) => {
        expect((await request('GET', `/api/v1/${table}/${records[table].foreign}`, readKey)).status).toBe(404);
        expect((await request('GET', `/api/v1/${table}/${records[table].own}`, readKey)).status).toBe(200);
    });

    it.each(Object.keys(payloads))('%s rejects a foreign write before persistence or dedup', async (table) => {
        const result = await request('POST', `/api/v1/${table}`, writeKey, {
            ...payloads[table], agent_id: other.id,
        });
        expect(result.status).toBe(403);
        const beforeOwner = await request('GET', `/api/v1/${table}/${records[table].foreign}`);
        expect(beforeOwner.status).toBe(200);
        expect(beforeOwner.data.agent_id).toBe(other.id);
    });

    it.each(['facts', 'decisions', 'tasks', 'events', 'projects'])('%s denies foreign deletion and preserves the record', async (table) => {
        const denied = await request('DELETE', `/api/v1/${table}/${records[table].foreign}`, writeKey);
        expect(denied.status).toBe(404);
        expect((await request('GET', `/api/v1/${table}/${records[table].foreign}`)).status).toBe(200);
        expect((await request('DELETE', `/api/v1/${table}/${records[table].own}`, readKey)).status).toBe(403);
        expect((await request('GET', `/api/v1/${table}/${records[table].own}`, readKey)).status).toBe(200);
    });

    it.each(['facts', 'tasks', 'projects'])('%s denies foreign updates and preserves content', async (table) => {
        const before = await request('GET', `/api/v1/${table}/${records[table].foreign}`);
        const denied = await request('PUT', `/api/v1/${table}/${records[table].foreign}`, writeKey, {
            content: 'Tampered foreign value', title: 'Tampered foreign value', name: 'Tampered foreign value',
        });
        expect(denied.status).toBe(404);
        const after = await request('GET', `/api/v1/${table}/${records[table].foreign}`);
        for (const field of ['content', 'title', 'name']) expect(after.data[field]).toEqual(before.data[field]);
    });

    it('agents list is identity-scoped and slug lookups enforce ownership', async () => {
        const list = await request('GET', '/api/v1/agents', readKey);
        expect(list.status).toBe(200);
        expect(list.data.agents.map((item: { id: string }) => item.id)).toEqual([agent.id]);
        expect((await request('GET', `/api/v1/agents/${agent.slug}`, readKey)).status).toBe(200);
        expect((await request('GET', `/api/v1/agents/${other.slug}`, readKey)).status).toBe(404);
        expect((await request('GET', `/api/v1/agents/${other.id}`, scopedAdminKey)).status).toBe(404);
    });

    it('scoped administrators cannot create agents or mutate another agent', async () => {
        expect((await request('POST', '/api/v1/agents', scopedAdminKey, {
            slug: `forbidden-${randomUUID()}`, display_name: 'Forbidden',
        })).status).toBe(403);
        expect((await request('PATCH', `/api/v1/agents/${other.id}`, scopedAdminKey, {
            display_name: 'Forbidden rename',
        })).status).toBe(404);
        expect((await request('PATCH', `/api/v1/agents/${other.slug}/core-memory`, writeKey, {
            forbidden_scope: true,
        })).status).toBe(404);
        const readback = await request('GET', `/api/v1/agents/${other.id}`);
        expect(readback.data.display_name).toBe('Authorization regression fixture');
        expect(readback.data.core_memory).not.toHaveProperty('forbidden_scope');
    });

    it('write-only and permissionless keys cannot read or recall', async () => {
        for (const key of [writeOnlyKey, emptyKey]) {
            expect((await request('GET', `/api/v1/facts/${records.facts.own}`, key)).status).toBe(403);
            expect((await request('POST', '/api/v1/recall', key, {
                query: 'Scope boundary', agent_id: agent.id,
            })).status).toBe(403);
        }
    });

    it('same-agent writers can create, read, update and delete memory', async () => {
        const stored = await request('POST', '/api/v1/facts', writeKey, { content: randomUUID() });
        expect(stored.status).toBe(201);
        expect(stored.data.agent_id).toBe(agent.id);
        const changed = await request('PUT', `/api/v1/facts/${stored.data.id}`, writeKey, { subject: 'Confirmed owned edit' });
        expect(changed.status).toBe(200);
        const readback = await request('GET', `/api/v1/facts/${stored.data.id}`, readKey);
        expect(readback.data.subject).toBe('Confirmed owned edit');
        expect((await request('DELETE', `/api/v1/facts/${stored.data.id}`, writeKey)).status).toBe(204);
        expect((await request('GET', `/api/v1/facts/${stored.data.id}`)).status).toBe(404);
    });

    it('session message and end operations cannot cross ownership', async () => {
        const path = `/api/v1/sessions/${records.sessions.foreign}`;
        expect((await request('GET', `${path}/messages`, readKey)).status).toBe(404);
        expect((await request('POST', `${path}/messages`, writeKey, { role: 'user', content: 'Forbidden append' })).status).toBe(404);
        expect((await request('POST', `${path}/end`, writeKey)).status).toBe(404);
        const readback = await request('GET', `${path}/messages`);
        expect(readback.data.messages).toHaveLength(1);
        expect((await request('GET', path)).data.ended_at).toBeNull();
        const own = await request('GET', `/api/v1/sessions/${records.sessions.own}/messages`, readKey);
        expect(own.status).toBe(200);
        expect(own.data.messages).toHaveLength(1);
    });

    it.each(['search', 'recall'])('%s rejects a foreign agent before calling any provider', async (route) => {
        expect((await request('POST', `/api/v1/${route}`, readKey, {
            query: 'Scope boundary', agent_id: other.id,
        })).status).toBe(403);
    });

    it('same-agent read-only search reaches the explicit unavailable-provider response', async () => {
        const result = await request('POST', '/api/v1/search', readKey, { query: 'Scope boundary', agent_id: agent.id });
        expect(result.status).toBe(503);
        expect(result.data.error).toBe('Embedding provider not configured');
    });

    it.each(['analytics/queries', 'decay/status', 'edges'])('%s cannot widen scope through filters', async (route) => {
        expect((await request('GET', `/api/v1/${route}?agent_id=${other.id}`, readKey)).status).toBe(403);
        expect((await request('GET', `/api/v1/${route}`, readKey)).status).toBe(200);
    });

    it('decay maintenance is scoped and read-only keys cannot trigger it', async () => {
        expect((await request('POST', '/api/v1/decay/sweep', readKey, { agent_id: agent.id })).status).toBe(403);
        expect((await request('POST', '/api/v1/decay/sweep', writeKey, { agent_id: other.id })).status).toBe(403);
        expect((await request('POST', '/api/v1/decay/sweep', writeKey, {})).status).toBe(200);
    });

    it('graph views and deletion do not cross ownership', async () => {
        expect((await request('GET', `/api/v1/edges/graph/fact/${records.facts.foreign}`, readKey)).status).toBe(404);
        const own = await request('GET', `/api/v1/edges/graph/fact/${records.facts.own}`, readKey);
        expect(own.status).toBe(200);
        expect(own.data.outgoing.map((item: { id: string }) => item.id)).toContain(records.edges.own);
        expect((await request('DELETE', `/api/v1/edges/${records.edges.foreign}`, writeKey)).status).toBe(404);
        const otherEdges = await request('GET', `/api/v1/edges?agent_id=${other.id}`);
        expect(otherEdges.data.edges.map((item: { id: string }) => item.id)).toContain(records.edges.foreign);
    });

    it('cross-agent graph edges cannot be created even by global administrators', async () => {
        for (const key of [writeKey, adminKey]) {
            expect((await request('POST', '/api/v1/edges', key, {
                agent_id: agent.id, source_type: 'fact', source_id: records.facts.own,
                target_type: 'task', target_id: records.tasks.foreign, relation: 'relates_to',
            })).status).toBe(404);
        }
        const own = await request('GET', `/api/v1/edges/graph/fact/${records.facts.own}`, readKey);
        expect(own.data.outgoing.every((edge: { target_id: string }) => edge.target_id !== records.tasks.foreign)).toBe(true);
    });

    it('tasks and decisions cannot link another agent project or session', async () => {
        expect((await request('POST', '/api/v1/tasks', writeKey, {
            agent_id: agent.id, title: randomUUID(), project_id: records.projects.foreign,
        })).status).toBe(404);
        expect((await request('POST', '/api/v1/decisions', writeKey, {
            agent_id: agent.id, title: randomUUID(), decision: 'Forbidden reference', session_id: records.sessions.foreign,
        })).status).toBe(404);
        const allowed = await request('POST', '/api/v1/tasks', writeKey, {
            agent_id: agent.id, title: randomUUID(), project_id: records.projects.own,
        });
        expect(allowed.status).toBe(201);
        const project = await request('GET', `/api/v1/projects/${records.projects.own}`, readKey);
        expect(project.data.tasks.map((task: { id: string }) => task.id)).toContain(allowed.data.id);
    });
});

describe('Legacy relationship isolation and global credential controls', () => {
    let agent: { id: string; slug: string };
    let other: { id: string; slug: string };
    let readKey: string;
    let writeKey: string;
    let globalReader: string;
    let globalWriter: string;
    let foreignWriter: string;
    let factId: string;
    let otherFactId: string;
    let taskId: string;
    let projectId: string;
    let validEdgeId: string;
    const conflictId = randomUUID();
    const outgoingId = randomUUID();
    const incomingId = randomUUID();
    const danglingId = randomUUID();
    const legacyChildId = randomUUID();

    beforeAll(async () => {
        agent = await createAgent();
        other = await createAgent();
        readKey = await createKey(agent.id, ['read']);
        writeKey = await createKey(agent.id, ['read', 'write']);
        foreignWriter = await createKey(other.id, ['read', 'write']);
        globalReader = await createKey(undefined, ['read']);
        globalWriter = await createKey(undefined, ['read', 'write']);
        for (const [who, id] of [['own', agent.id], ['other', other.id]]) {
            const fact = await request('POST', '/api/v1/facts', adminKey, {
                agent_id: id, content: `Legacy boundary evidence ${who} ${randomUUID()}`,
            });
            expect(fact.status).toBe(201);
            if (who === 'own') factId = fact.data.id;
            else otherFactId = fact.data.id;
        }
        const task = await request('POST', '/api/v1/tasks', adminKey, { agent_id: agent.id, title: randomUUID() });
        expect(task.status).toBe(201);
        taskId = task.data.id;
        const project = await request('POST', '/api/v1/projects', adminKey, { agent_id: agent.id, name: randomUUID() });
        expect(project.status).toBe(201);
        projectId = project.data.id;
        const edge = await request('POST', '/api/v1/edges', adminKey, {
            agent_id: agent.id, source_type: 'fact', source_id: factId,
            target_type: 'task', target_id: taskId, relation: 'relates_to', metadata: { valid_control: true },
        });
        expect(edge.status).toBe(201);
        validEdgeId = edge.data.id;
        await seedLegacyRows(`INSERT INTO memory_edges
            (id, agent_id, source_type, source_id, target_type, target_id, relation, weight, metadata, created_at)
            VALUES
            ($1, $2, 'fact', $3, 'task', $4, 'references', 0.25, '{"legacy_owner":true}', NOW()),
            ($5, $6, 'fact', $3, 'fact', $7, 'relates_to', 1, '{"foreign_outgoing":true}', NOW() + INTERVAL '1 second'),
            ($8, $6, 'fact', $7, 'fact', $3, 'relates_to', 1, '{"foreign_incoming":true}', NOW() + INTERVAL '1 second'),
            ($9, $6, 'fact', $3, 'task', $10, 'relates_to', 1, '{"dangling":true}', NOW() + INTERVAL '1 second')`,
        [conflictId, other.id, factId, taskId, outgoingId, agent.id, otherFactId, incomingId, danglingId, randomUUID()]);
        await seedLegacyRows('INSERT INTO tasks(id, agent_id, project_id, title) VALUES ($1, $2, $3, $4)',
            [legacyChildId, other.id, projectId, 'Foreign legacy child']);
    }, 30000);

    it('a conflicting edge upsert cannot mutate or return a foreign-owned legacy edge', async () => {
        const result = await request('POST', '/api/v1/edges', writeKey, {
            agent_id: agent.id, source_type: 'fact', source_id: factId,
            target_type: 'task', target_id: taskId, relation: 'references', weight: 9, metadata: { overwritten: true },
        });
        expect(result.status).toBe(404);
        // Repair only the fixture owner so its original weight/metadata become observable by API.
        // The test never queries the database to assert implementation internals.
        await seedLegacyRows('UPDATE memory_edges SET agent_id = $1 WHERE id = $2', [agent.id, conflictId]);
        const visible = await request('GET', `/api/v1/edges?source_id=${factId}&relation=references`, readKey);
        expect(visible.status).toBe(200);
        const edge = visible.data.edges.find((item: { id: string }) => item.id === conflictId);
        expect(edge).toBeDefined();
        expect(edge.weight).toBe(0.25);
        expect(edge.metadata).toEqual({ legacy_owner: true });
        const allowed = await request('POST', '/api/v1/edges', writeKey, {
            source_type: 'fact', source_id: factId, target_type: 'task', target_id: taskId,
            relation: 'references', weight: 0.5, metadata: { same_owner: true },
        });
        expect(allowed.status).toBe(201);
        expect(allowed.data.id).toBe(conflictId);
        const updated = await request('GET', `/api/v1/edges?source_id=${factId}&relation=references`, readKey);
        expect(updated.data.edges.find((item: { id: string }) => item.id === conflictId).metadata).toEqual({ same_owner: true });
    });

    it('edge lists exclude foreign endpoints and dangling relationships before pagination', async () => {
        const result = await request('GET', `/api/v1/edges?source_id=${factId}&relation=relates_to&limit=1`, readKey);
        expect(result.status).toBe(200);
        expect(result.data.edges.map((edge: { id: string }) => edge.id)).toEqual([validEdgeId]);
        const all = await request('GET', '/api/v1/edges', readKey);
        for (const id of [outgoingId, incomingId, danglingId]) {
            expect(all.data.edges.map((edge: { id: string }) => edge.id)).not.toContain(id);
        }
    });

    it('graph views suppress invalid incoming and outgoing legacy relationships', async () => {
        const result = await request('GET', `/api/v1/edges/graph/fact/${factId}`, readKey);
        expect(result.status).toBe(200);
        expect(result.data.outgoing.map((edge: { id: string }) => edge.id)).toContain(validEdgeId);
        const edges = [...result.data.outgoing, ...result.data.incoming];
        for (const id of [outgoingId, incomingId, danglingId]) {
            expect(edges.map((edge: { id: string }) => edge.id)).not.toContain(id);
        }
    });

    it('related recall excludes legacy foreign node content but includes valid owned content', async () => {
        const own = await request('GET', `/api/v1/facts/${factId}`, readKey);
        const result = await request('POST', '/api/v1/recall', readKey, {
            query: own.data.content, types: ['fact'], include_related: true,
        });
        expect(result.status).toBe(200);
        const match = result.data.results.find((item: { id: string }) => item.id === factId);
        expect(match).toBeDefined();
        expect(match.related.map((item: { id: string }) => item.id)).toContain(taskId);
        expect(match.related.map((item: { id: string }) => item.id)).not.toContain(otherFactId);
    });

    it('project hydration excludes legacy foreign children and preserves owned children', async () => {
        const owned = await request('POST', '/api/v1/tasks', writeKey, { title: randomUUID(), project_id: projectId });
        expect(owned.status).toBe(201);
        const result = await request('GET', `/api/v1/projects/${projectId}`, readKey);
        expect(result.status).toBe(200);
        expect(result.data.tasks.map((task: { id: string }) => task.id)).toContain(owned.data.id);
        expect(result.data.tasks.map((task: { id: string }) => task.id)).not.toContain(legacyChildId);
    });

    it('deleting an owned project cannot mutate its foreign legacy child', async () => {
        const before = await snapshot('tasks', legacyChildId, foreignWriter);
        expect(before.project_id).toBe(projectId);
        expect((await request('DELETE', `/api/v1/projects/${projectId}`, writeKey)).status).toBe(409);
        const after = await snapshot('tasks', legacyChildId, foreignWriter);
        expect(after.project_id).toBe(projectId);
        expect(after.updated_at).toBe(before.updated_at);
        expect((await request('GET', `/api/v1/projects/${projectId}`, readKey)).status).toBe(200);
    });

    it.each([
        ['facts', 'superseded_by', 'content'],
        ['tasks', 'blocked_by', 'title'],
        ['events', 'caused_by', 'title'],
    ])('%s deletion cannot clear a foreign dependent reference', async (table, column, field) => {
        const ownFields = { agent_id: agent.id, [field]: randomUUID(), ...(table === 'events' ? { event_type: 'milestone' } : {}) };
        const parent = await request('POST', `/api/v1/${table}`, writeKey, ownFields);
        expect(parent.status).toBe(201);
        const child = await request('POST', `/api/v1/${table}`, foreignWriter, {
            ...ownFields, agent_id: other.id, [field]: randomUUID(),
        });
        expect(child.status).toBe(201);
        await seedLegacyRows(`UPDATE ${table} SET ${column} = $1 WHERE id = $2`, [parent.data.id, child.data.id]);
        const before = await snapshot(table, child.data.id, foreignWriter);
        expect((await request('DELETE', `/api/v1/${table}/${parent.data.id}`, writeKey)).status).toBe(409);
        const after = await snapshot(table, child.data.id, foreignWriter);
        expect(after[column]).toBe(parent.data.id);
        expect(after.updated_at).toEqual(before.updated_at);
        expect((await request('GET', `/api/v1/${table}/${parent.data.id}`, readKey)).status).toBe(200);
        // An owned parent with no legacy dependents remains deletable.
        const independent = await request('POST', `/api/v1/${table}`, writeKey, { ...ownFields, [field]: randomUUID() });
        expect(independent.status).toBe(201);
        expect((await request('DELETE', `/api/v1/${table}/${independent.data.id}`, writeKey)).status).toBe(204);
        expect((await request('GET', `/api/v1/${table}/${independent.data.id}`, readKey)).status).toBe(404);
    });

    it('session lists and counts exclude foreign-owned messages under an owned session', async () => {
        const session = await request('POST', '/api/v1/sessions', writeKey, {});
        expect(session.status).toBe(201);
        const foreignId = randomUUID();
        await seedLegacyRows(`INSERT INTO session_messages (id, session_id, agent_id, role, content, created_at)
            VALUES ($1, $2, $3, 'user', $4, NOW() - INTERVAL '1 day')`,
        [foreignId, session.data.id, other.id, 'Foreign session content must never be exposed']);
        const own = await request('POST', `/api/v1/sessions/${session.data.id}/messages`, writeKey, {
            role: 'user', content: 'Owned session content remains visible',
        });
        expect(own.status).toBe(201);
        const result = await request('GET', `/api/v1/sessions/${session.data.id}/messages?limit=1`, readKey);
        expect(result.status).toBe(200);
        expect(result.data.messages.map((message: { id: string }) => message.id)).toEqual([own.data.message.id]);
        expect(result.data.messages[0].content).toBe('Owned session content remains visible');
        const counted = await request('GET', `/api/v1/sessions/${session.data.id}`, readKey);
        expect(counted.status).toBe(200);
        expect(counted.data.message_count).toBe(1);
        const all = await request('GET', `/api/v1/sessions/${session.data.id}/messages`, readKey);
        expect(all.data.messages.map((message: { id: string }) => message.id)).toEqual([own.data.message.id]);
    });

    it('deletion waits for a concurrent foreign reference and rejects it without mutation', async () => {
        const parent = await request('POST', '/api/v1/projects', writeKey, { name: randomUUID() });
        const child = await request('POST', '/api/v1/tasks', foreignWriter, { title: randomUUID() });
        expect(parent.status).toBe(201);
        expect(child.status).toBe(201);
        await withLegacyConnection(async client => {
            await client.query('BEGIN');
            await client.query('UPDATE tasks SET project_id = $1 WHERE id = $2', [parent.data.id, child.data.id]);
            const deleting = request('DELETE', `/api/v1/projects/${parent.data.id}`, writeKey);
            try {
                let overlapping = false;
                const deadline = Date.now() + 3000;
                while (Date.now() < deadline) {
                    const observed = await client.query<{ overlapping: boolean }>(`SELECT EXISTS (
                        SELECT 1 FROM pg_stat_activity WHERE datname = current_database()
                        AND pid <> pg_backend_pid() AND wait_event_type = 'Lock'
                        AND query ILIKE '%projects%'
                    ) AS overlapping`);
                    overlapping = observed.rows[0].overlapping;
                    if (overlapping) break;
                    await new Promise(resolve => setTimeout(resolve, 20));
                }
                expect(overlapping).toBe(true); // Prove controlled overlap, not two sequential requests.
                await client.query('COMMIT');
            } finally {
                await client.query('ROLLBACK'); // Release fixture locks even if the observation failed.
            }
            expect((await deleting).status).toBe(409);
        });
        const readback = await snapshot('tasks', child.data.id, foreignWriter);
        expect(readback.project_id).toBe(parent.data.id);
        expect((await request('GET', `/api/v1/projects/${parent.data.id}`, readKey)).status).toBe(200);
    }, 15000);

    it('recall excludes an owned message attached to a foreign session', async () => {
        const a = await request('POST', '/api/v1/sessions', writeKey, {});
        const b = await request('POST', '/api/v1/sessions', foreignWriter, {});
        expect(a.status).toBe(201);
        expect(b.status).toBe(201);
        const ownId = randomUUID();
        const invalidId = randomUUID();
        const query = `Legacy parent ownership ${randomUUID()}`;
        await seedLegacyRows(`INSERT INTO session_messages(id, session_id, agent_id, role, content)
            VALUES ($1, $2, $3, 'user', $4), ($5, $6, $3, 'user', $7)`,
        [ownId, a.data.id, agent.id, `${query} owned`, invalidId, b.data.id, `${query} invalid`]);
        const result = await request('POST', '/api/v1/recall', readKey, {
            query, types: ['session_message'], include_related: false,
        });
        expect(result.status).toBe(200);
        expect(result.data.results.map((item: { id: string }) => item.id)).toContain(ownId);
        expect(result.data.results.map((item: { id: string }) => item.id)).not.toContain(invalidId);
    });

    it('limited global reader can read explicit agents but cannot mutate or create agents', async () => {
        for (const id of [factId, otherFactId]) expect((await request('GET', `/api/v1/facts/${id}`, globalReader)).status).toBe(200);
        const list = await request('GET', '/api/v1/agents', globalReader);
        expect(list.data.agents.map((item: { id: string }) => item.id)).toContain(agent.id);
        expect(list.data.agents.map((item: { id: string }) => item.id)).toContain(other.id);
        expect((await request('POST', '/api/v1/agents', globalReader, { slug: randomUUID(), display_name: 'Denied' })).status).toBe(403);
        expect((await request('PUT', `/api/v1/facts/${factId}`, globalReader, { content: 'Denied edit' })).status).toBe(403);
    });

    it('limited global writer can access agents but cannot create agents or run global maintenance', async () => {
        const stored = await request('POST', '/api/v1/tasks', globalWriter, { agent_id: other.id, title: randomUUID() });
        expect(stored.status).toBe(201);
        expect((await request('GET', `/api/v1/tasks/${stored.data.id}`, globalReader)).data.agent_id).toBe(other.id);
        expect((await request('POST', '/api/v1/agents', globalWriter, { slug: randomUUID(), display_name: 'Denied' })).status).toBe(403);
        expect((await request('POST', '/api/v1/decay/sweep', globalWriter, {})).status).toBe(403);
        expect((await request('POST', '/api/v1/decay/sweep', globalWriter, { agent_id: agent.id })).status).toBe(200);
    });

    it('key metadata listing is scoped and foreign revocation is denied', async () => {
        const keys = await request('GET', '/api/v1/keys', readKey);
        expect(keys.status).toBe(200);
        expect(keys.data.keys.length).toBeGreaterThan(0);
        expect(keys.data.keys.every((key: { agent_id: string }) => key.agent_id === agent.id)).toBe(true);
        const foreignKeys = await request('GET', `/api/v1/keys?agent_id=${other.id}`);
        expect(foreignKeys.status).toBe(200);
        expect(foreignKeys.data.keys.length).toBeGreaterThan(0);
        const id = foreignKeys.data.keys[0].id;
        expect((await request('DELETE', `/api/v1/keys/${id}`, writeKey)).status).toBe(404);
        const after = await request('GET', `/api/v1/keys?agent_id=${other.id}`);
        expect(after.data.keys.find((key: { id: string }) => key.id === id).revoked_at).toBeNull();
        expect((await request('GET', `/api/v1/facts/${otherFactId}`, foreignWriter)).status).toBe(200);
    });
});
