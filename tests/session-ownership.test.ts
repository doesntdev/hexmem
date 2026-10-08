import { randomUUID } from 'node:crypto';
import { expect, it } from 'vitest';
import { seedLegacyRows } from './legacy-fixtures.js';

const base = process.env.HEXMEM_TEST_URL || 'http://localhost:3400';
const admin = process.env.HEXMEM_TEST_KEY || 'hexmem_dev_key';
async function api(method: string, path: string, body?: Record<string, unknown>, key = admin) {
    const r = await fetch(base + path, {
        method, headers: { Authorization: `Bearer ${key}`, ...(body ? { 'Content-Type': 'application/json' } : {}) },
        body: body ? JSON.stringify(body) : undefined, signal: AbortSignal.timeout(10000),
    });
    return { status: r.status, data: await r.json() };
}

it.skipIf(process.env.HEXMEM_TEST_PROVIDER_FIXTURE !== '1')('extraction hydrates only messages owned by their parent session', async () => {
    const a = await api('POST', '/api/v1/agents', { slug: `transport-${randomUUID()}`, display_name: 'Transport fixture A' });
    const b = await api('POST', '/api/v1/agents', { slug: `transport-${randomUUID()}`, display_name: 'Transport fixture B' });
    expect(a.status).toBe(201);
    expect(b.status).toBe(201);
    const credential = await api('POST', '/api/v1/keys', { name: 'Session ownership', agent_id: a.data.id, permissions: ['read', 'write'] });
    expect(credential.status).toBe(201);
    const key = credential.data.key;
    const session = await api('POST', '/api/v1/sessions', {}, key);
    expect(session.status).toBe(201);
    const forbidden = `FOREIGN-TRANSCRIPT-${randomUUID()}`;
    const owned = `OWNED-TRANSCRIPT-${randomUUID()}`;
    await seedLegacyRows(`INSERT INTO session_messages (session_id, agent_id, role, content)
        VALUES ($1, $2, 'user', $3)`, [session.data.id, b.data.id, forbidden]);
    const stored = await api('POST', `/api/v1/sessions/${session.data.id}/messages`, { role: 'user', content: owned }, key);
    expect(stored.status).toBe(201);
    expect(stored.data.extracted.facts).toBe(1); // Explicit transport fixture, not a real model.
    const facts = await api('GET', '/api/v1/facts', undefined, key);
    expect(facts.status).toBe(200);
    expect(facts.data.facts).toHaveLength(1);
    expect(facts.data.facts[0].content).toContain(owned);
    expect(facts.data.facts[0].content).not.toContain(forbidden);
    const ended = await api('POST', `/api/v1/sessions/${session.data.id}/end`, undefined, key);
    expect(ended.status).toBe(200);
    expect(ended.data.summary).toContain('Transport fixture summary');
    expect(ended.data.summary).toContain(owned);
    expect(ended.data.summary).not.toContain(forbidden);
    const readback = await api('GET', `/api/v1/sessions/${session.data.id}`, undefined, key);
    expect(readback.data.summary).toBe(ended.data.summary);
    expect(readback.data.message_count).toBe(1);
});

it.skipIf(process.env.HEXMEM_TEST_PROVIDER_FIXTURE !== '1')('summary excludes mismatched child ownership with an owned-message control', async () => {
    const a = await api('POST', '/api/v1/agents', { slug: `summary-${randomUUID()}`, display_name: 'Summary A' });
    const b = await api('POST', '/api/v1/agents', { slug: `summary-${randomUUID()}`, display_name: 'Summary B' });
    expect(a.status).toBe(201);
    expect(b.status).toBe(201);
    const credential = await api('POST', '/api/v1/keys', { name: 'Summary ownership', agent_id: a.data.id, permissions: ['read', 'write'] });
    expect(credential.status).toBe(201);
    const session = await api('POST', '/api/v1/sessions', {}, credential.data.key);
    expect(session.status).toBe(201);
    const owned = `OWNED-SUMMARY-${randomUUID()}`;
    const foreign = `FOREIGN-SUMMARY-${randomUUID()}`;
    await seedLegacyRows(`INSERT INTO session_messages(session_id, agent_id, role, content)
        VALUES ($1, $2, 'user', $3), ($1, $4, 'user', $5)`,
    [session.data.id, a.data.id, owned, b.data.id, foreign]);
    const ended = await api('POST', `/api/v1/sessions/${session.data.id}/end`, undefined, credential.data.key);
    expect(ended.status).toBe(200);
    expect(ended.data.summary).toContain('Transport fixture summary');
    expect(ended.data.summary).toContain(owned);
    expect(ended.data.summary).not.toContain(foreign);
    const readback = await api('GET', `/api/v1/sessions/${session.data.id}`, undefined, credential.data.key);
    expect(readback.status).toBe(200);
    expect(readback.data.summary).toBe(ended.data.summary);
});

it.skipIf(process.env.HEXMEM_TEST_PROVIDER_FIXTURE !== '1')('semantic search excludes messages attached to a foreign-owned session', async () => {
    const a = await api('POST', '/api/v1/agents', { slug: `search-${randomUUID()}`, display_name: 'Search A' });
    const b = await api('POST', '/api/v1/agents', { slug: `search-${randomUUID()}`, display_name: 'Search B' });
    expect(a.status).toBe(201);
    expect(b.status).toBe(201);
    const credential = await api('POST', '/api/v1/keys', { name: 'Search ownership', agent_id: a.data.id, permissions: ['read', 'write'] });
    expect(credential.status).toBe(201);
    const sa = await api('POST', '/api/v1/sessions', { agent_id: a.data.id });
    const sb = await api('POST', '/api/v1/sessions', { agent_id: b.data.id });
    expect(sa.status).toBe(201);
    expect(sb.status).toBe(201);
    const valid = randomUUID();
    const invalid = randomUUID();
    const vector = [1, ...Array(767).fill(0)]; // Shape-only transport fixture; no semantic-quality claim.
    await seedLegacyRows(`INSERT INTO session_messages(id, session_id, agent_id, role, content, embedding)
        VALUES ($1, $2, $3, 'user', 'Owned search fixture', $4::vector),
               ($5, $6, $3, 'user', 'Invalid search fixture', $4::vector)`,
    [valid, sa.data.id, a.data.id, `[${vector.join(',')}]`, invalid, sb.data.id]);
    const result = await api('POST', '/api/v1/search', {
        query: 'ownership fixture', types: ['session_message'], limit: 10,
    }, credential.data.key);
    expect(result.status).toBe(200);
    expect(result.data.results.map((item: { id: string }) => item.id)).toContain(valid);
    expect(result.data.results.map((item: { id: string }) => item.id)).not.toContain(invalid);
});
