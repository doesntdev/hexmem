import { randomUUID } from 'node:crypto';
import { beforeAll, describe, expect, it } from 'vitest';
import { seedLegacyRows } from './legacy-fixtures.js';

const base = process.env.HEXMEM_TEST_URL || 'http://localhost:3400';
const bootstrapKey = process.env.HEXMEM_TEST_KEY || 'hexmem_dev_key';
async function api(method: string, path: string, key: string, body?: unknown) {
    const res = await fetch(base + path, {
        method,
        headers: { Authorization: `Bearer ${key}`, ...(body === undefined ? {} : { 'Content-Type': 'application/json' }) },
        body: body === undefined ? undefined : JSON.stringify(body),
        signal: AbortSignal.timeout(10000),
    });
    const text = await res.text();
    return { status: res.status, data: text ? JSON.parse(text) : null };
}

describe('API key administration', () => {
    let admin: string;
    let agentId: string;
    let writer: string;
    const ordinaryCredentials = new Map<string, string>();
    const credentialSpecs: Array<[string, string[] | undefined, boolean]> = [
        ['scoped reader', ['read'], true], ['scoped writer', ['read', 'write'], true],
        ['scoped admin', ['admin'], true], ['scoped deny-all', [], true],
        ['global reader', ['read'], false], ['global writer', ['read', 'write'], false],
        ['global write-only', ['write'], false], ['global deny-all', [], false],
    ];
    let victimId: string;
    let victim: string;
    const invalidInputs: Array<[string, unknown]> = [
        ['missing name', {}], ['blank name', { name: '   ' }], ['numeric name', { name: 123 }],
        ['object name', { name: { label: 'invalid' } }], ['oversized name', { name: 'x'.repeat(201) }],
        ['null body', null], ['array body', []],
        ['unknown permission', { name: 'Invalid permission', permissions: ['root'] }],
        ['duplicate permission', { name: 'Duplicate grant', permissions: ['admin', 'admin'] }],
        ['string permissions', { name: 'Coerced grant', permissions: '{admin}' }],
        ['null permissions', { name: 'Null grant', permissions: null }],
        ['null scope element', { name: 'Bad permission element', permissions: [null] }],
        ['malformed scope', { name: 'Bad scope', agent_id: 'not-a-uuid' }],
        ['blank scope', { name: 'Blank scope', agent_id: '' }],
        ['array scope', { name: 'Array scope', agent_id: [randomUUID()] }],
        ['zero rate', { name: 'Zero rate', rate_limit: 0 }],
        ['negative rate', { name: 'Negative rate', rate_limit: -1 }],
        ['fractional rate', { name: 'Fractional rate', rate_limit: 1.5 }],
        ['string rate', { name: 'Coerced rate', rate_limit: '1000' }],
        ['null rate', { name: 'Null rate', rate_limit: null }],
        ['overflow rate', { name: 'Overflow rate', rate_limit: 2147483648 }],
        ['invalid expiry', { name: 'Invalid expiry', expires_at: 'not-a-date' }],
        ['date-only expiry', { name: 'Date only', expires_at: '2099-01-01' }],
        ['timezone-free expiry', { name: 'No timezone', expires_at: '2099-01-01T00:00:00' }],
        ['impossible calendar expiry', { name: 'February overflow', expires_at: '2099-02-30T00:00:00Z' }],
        ['past expiry', { name: 'Past expiry', expires_at: '2000-01-01T00:00:00Z' }],
        ['unknown input field', { name: 'Ignored privilege field', super_admin: true }],
    ];

    beforeAll(async () => {
        const root = await api('POST', '/api/v1/keys', bootstrapKey, {
            name: `Key administration root ${randomUUID()}`, permissions: ['admin'],
        });
        expect(root.status).toBe(201);
        admin = root.data.key;
        const agent = await api('POST', '/api/v1/agents', admin, { slug: `keys-${randomUUID()}`, display_name: 'Key admin fixture' });
        expect(agent.status).toBe(201);
        agentId = agent.data.id;
        const limited = await api('POST', '/api/v1/keys', admin, {
            name: 'Ordinary writer', agent_id: agentId, permissions: ['read', 'write'],
        });
        expect(limited.status).toBe(201);
        writer = limited.data.key;
        for (const [name, permissions, scoped] of credentialSpecs) {
            const issued = await api('POST', '/api/v1/keys', admin, {
                name, permissions, ...(scoped ? { agent_id: agentId } : {}),
            });
            expect(issued.status).toBe(201);
            ordinaryCredentials.set(name, issued.data.key);
        }
        const target = await api('POST', '/api/v1/keys', admin, {
            name: 'Revocation protection target', agent_id: agentId, permissions: ['read'],
        });
        expect(target.status).toBe(201);
        victimId = target.data.id;
        victim = target.data.key;
    }, 30000);

    it('an agent writer cannot mint a global administrator key', async () => {
        const name = `Forbidden elevation ${randomUUID()}`;
        const denied = await api('POST', '/api/v1/keys', writer, { name, permissions: ['admin'] });
        expect(denied.status).toBe(403);
        expect(denied.data).not.toHaveProperty('key');
        const readback = await api('GET', '/api/v1/keys', admin);
        expect(readback.status).toBe(200);
        expect(readback.data.keys.some((key: { name: string }) => key.name === name)).toBe(false);
    });

    it.each(invalidInputs)('rejects %s without persisting a key', async (_label, body) => {
        const before = await api('GET', '/api/v1/keys', admin);
        expect(before.status).toBe(200);
        const issued = await api('POST', '/api/v1/keys', admin, body);
        expect(issued.status).toBe(400);
        expect(issued.data).not.toHaveProperty('key');
        const after = await api('GET', '/api/v1/keys', admin);
        expect(after.status).toBe(200);
        expect(after.data.keys.map((key: { id: string }) => key.id).sort()).toEqual(before.data.keys.map((key: { id: string }) => key.id).sort());
    });

    it('a missing but valid agent UUID returns 404 with no issued key', async () => {
        const name = `Missing agent ${randomUUID()}`;
        const issued = await api('POST', '/api/v1/keys', admin, { name, agent_id: randomUUID() });
        expect(issued.status).toBe(404);
        expect(issued.data).not.toHaveProperty('key');
        const after = await api('GET', '/api/v1/keys', admin);
        expect(after.data.keys.some((key: { name: string }) => key.name === name)).toBe(false);
    });

    it('creation responses carrying a raw key are not cacheable', async () => {
        const response = await fetch(base + '/api/v1/keys', {
            method: 'POST', headers: { Authorization: `Bearer ${admin}`, 'Content-Type': 'application/json' },
            body: JSON.stringify({ name: `Cache fixture ${randomUUID()}`, agent_id: agentId, permissions: ['read'] }),
        });
        expect(response.status).toBe(201);
        expect(response.headers.get('cache-control')).toBe('no-store');
        await response.json();
    });

    it.each(credentialSpecs)('%s cannot delegate or inspect credentials, including HEAD', async (label) => {
        const key = ordinaryCredentials.get(label)!;
        const name = `Denied delegation ${randomUUID()}`;
        const create = await api('POST', '/api/v1/keys', key, { name, permissions: ['admin'], agent_id: null });
        expect(create.status).toBe(403);
        expect(create.data).not.toHaveProperty('key');
        for (const path of ['/api/v1/keys', `/api/v1/keys?agent_id=${agentId}`]) {
            const listed = await api('GET', path, key);
            expect(listed.status).toBe(403);
            expect(listed.data).not.toHaveProperty('keys');
            expect((await api('HEAD', path, key)).status).toBe(403);
        }
        expect((await api('DELETE', `/api/v1/keys/${victimId}`, key)).status).toBe(403);
        expect((await api('DELETE', `/api/v1/keys/${randomUUID()}`, key)).status).toBe(403);
        const readback = await api('GET', '/api/v1/keys', admin);
        expect(readback.status).toBe(200);
        expect(readback.data.keys.some((item: { name: string }) => item.name === name)).toBe(false);
        expect(readback.data.keys.find((item: { id: string }) => item.id === victimId).revoked_at).toBeNull();
        expect((await api('GET', `/api/v1/agents/${agentId}`, victim)).status).toBe(200);
    });

    it('a stored global admin lists metadata without raw values or hashes', async () => {
        const list = await api('GET', `/api/v1/keys?agent_id=${agentId}`, admin);
        expect(list.status).toBe(200);
        expect(list.data.keys.length).toBeGreaterThan(0);
        expect(list.data.total).toBe(list.data.keys.length);
        const columns = ['id', 'key_prefix', 'name', 'agent_id', 'permissions', 'rate_limit', 'expires_at', 'last_used_at', 'created_at', 'revoked_at'];
        for (const key of list.data.keys) {
            expect(Object.keys(key).sort()).toEqual([...columns].sort());
            expect(key.agent_id).toBe(agentId);
        }
        expect((await api('HEAD', '/api/v1/keys', admin)).status).toBe(200);
    });

    it('a stored global admin explicitly issues scoped metadata and the resulting key stays scoped', async () => {
        const expires = new Date(Date.now() + 600000).toISOString();
        const name = `Exact metadata ${randomUUID()}`;
        const issued = await api('POST', '/api/v1/keys', admin, {
            name, agent_id: agentId, permissions: ['read'], rate_limit: 17, expires_at: expires,
        });
        expect(issued.status).toBe(201);
        expect(/^hxm_[0-9a-f]{32}$/.test(issued.data.key)).toBe(true);
        const list = await api('GET', `/api/v1/keys?agent_id=${agentId}`, admin);
        const metadata = list.data.keys.find((key: { id: string }) => key.id === issued.data.id);
        expect(metadata).toBeDefined();
        expect(metadata.name).toBe(name);
        expect(metadata.permissions).toEqual(['read']);
        expect(metadata.rate_limit).toBe(17);
        expect(metadata.expires_at).toBe(expires);
        const actual = await api('GET', `/api/v1/agents/${agentId}`, issued.data.key);
        expect(actual.status).toBe(200);
        const foreign = await api('POST', '/api/v1/agents', admin, { slug: `foreign-${randomUUID()}`, display_name: 'Foreign fixture' });
        expect(foreign.status).toBe(201);
        expect((await api('GET', `/api/v1/agents/${foreign.data.id}`, issued.data.key)).status).toBe(404);
        expect((await api('POST', '/api/v1/facts', issued.data.key, { agent_id: agentId, content: randomUUID() })).status).toBe(403);
    });

    it('omitted fields have explicit defaults but an empty permission set never gains defaults', async () => {
        const defaulted = await api('POST', '/api/v1/keys', admin, { name: `Defaults ${randomUUID()}` });
        const empty = await api('POST', '/api/v1/keys', admin, { name: `Deny all ${randomUUID()}`, agent_id: null, permissions: [], expires_at: null });
        expect(defaulted.status).toBe(201);
        expect(empty.status).toBe(201);
        const list = await api('GET', '/api/v1/keys', admin);
        const d = list.data.keys.find((key: { id: string }) => key.id === defaulted.data.id);
        expect(d.agent_id).toBeNull();
        expect(d.permissions).toEqual(['read', 'write']);
        expect(d.rate_limit).toBe(1000);
        expect(d.expires_at).toBeNull();
        const e = list.data.keys.find((key: { id: string }) => key.id === empty.data.id);
        expect(e.agent_id).toBeNull();
        expect(e.permissions).toEqual([]);
        expect((await api('GET', `/api/v1/agents/${agentId}`, empty.data.key)).status).toBe(403);
        expect((await api('GET', `/api/v1/agents/${agentId}`, defaulted.data.key)).status).toBe(200);
        expect((await api('POST', '/api/v1/keys', defaulted.data.key, { name: 'No delegation' })).status).toBe(403);
    });

    it('global admin can revoke a scoped key; the next authenticated request is denied', async () => {
        const target = await api('POST', '/api/v1/keys', admin, { name: randomUUID(), agent_id: agentId, permissions: ['read'] });
        expect(target.status).toBe(201);
        expect((await api('GET', `/api/v1/agents/${agentId}`, target.data.key)).status).toBe(200);
        expect((await api('DELETE', `/api/v1/keys/${target.data.id}`, admin)).status).toBe(200);
        const list = await api('GET', '/api/v1/keys', admin);
        expect(list.data.keys.find((key: { id: string }) => key.id === target.data.id).revoked_at).not.toBeNull();
        expect((await api('GET', `/api/v1/agents/${agentId}`, target.data.key)).status).toBe(401);
        expect((await api('DELETE', `/api/v1/keys/${target.data.id}`, admin)).status).toBe(404);
    });

    it('revoking a global admin stops its own issuance authority on the next request', async () => {
        const target = await api('POST', '/api/v1/keys', admin, { name: randomUUID(), permissions: ['admin'] });
        expect(target.status).toBe(201);
        expect((await api('GET', '/api/v1/keys', target.data.key)).status).toBe(200);
        expect((await api('DELETE', `/api/v1/keys/${target.data.id}`, admin)).status).toBe(200);
        const name = `Revoked issuer ${randomUUID()}`;
        const denied = await api('POST', '/api/v1/keys', target.data.key, { name, permissions: ['admin'] });
        expect(denied.status).toBe(401);
        expect(denied.data).not.toHaveProperty('key');
        const list = await api('GET', '/api/v1/keys', admin);
        expect(list.data.keys.some((key: { name: string }) => key.name === name)).toBe(false);
    });

    it('an expired administrator cannot list or create credentials', async () => {
        const target = await api('POST', '/api/v1/keys', admin, { name: randomUUID(), permissions: ['admin'], expires_at: new Date(Date.now() + 600000).toISOString() });
        expect(target.status).toBe(201);
        expect((await api('GET', '/api/v1/keys', target.data.key)).status).toBe(200);
        await seedLegacyRows("UPDATE api_keys SET expires_at = NOW() - INTERVAL '1 second' WHERE id = $1", [target.data.id]);
        expect((await api('GET', '/api/v1/keys', target.data.key)).status).toBe(401);
        const name = `Expired issuer ${randomUUID()}`;
        expect((await api('POST', '/api/v1/keys', target.data.key, { name })).status).toBe(401);
        const list = await api('GET', '/api/v1/keys', admin);
        expect(list.data.keys.some((key: { name: string }) => key.name === name)).toBe(false);
    });

    it.each([[null], [['admin', 'root']], [['admin', 'admin']], [[null]]])('malformed legacy grants fail authentication rather than conferring administration (%j)', async (permissions) => {
        const target = await api('POST', '/api/v1/keys', admin, { name: randomUUID(), permissions: ['admin'] });
        expect(target.status).toBe(201);
        await seedLegacyRows('UPDATE api_keys SET permissions = $1 WHERE id = $2', [permissions, target.data.id]);
        const list = await api('GET', '/api/v1/keys', target.data.key);
        expect(list.status).toBe(401);
        expect(list.data).not.toHaveProperty('keys');
    });

    it('non-finite legacy expiry does not authenticate an administrator', async () => {
        const target = await api('POST', '/api/v1/keys', admin, { name: randomUUID(), permissions: ['admin'] });
        expect(target.status).toBe(201);
        await seedLegacyRows("UPDATE api_keys SET expires_at = 'infinity'::timestamptz WHERE id = $1", [target.data.id]);
        expect((await api('GET', '/api/v1/keys', target.data.key)).status).toBe(401);
    });

    it('valid timezone offsets, maximum names and rate boundaries survive metadata readback', async () => {
        for (const rate of [1, 2147483647]) {
            const name = `${randomUUID()}${'x'.repeat(164)}`;
            expect(name.length).toBe(200);
            const expires = '2099-02-28T23:59:59.123+02:00';
            const issued = await api('POST', '/api/v1/keys', admin, {
                name, agent_id: agentId, permissions: ['write', 'read'], rate_limit: rate, expires_at: expires,
            });
            expect(issued.status).toBe(201);
            const list = await api('GET', '/api/v1/keys', admin);
            const stored = list.data.keys.find((key: { id: string }) => key.id === issued.data.id);
            expect(stored.name).toBe(name);
            expect(stored.permissions).toEqual(['write', 'read']);
            expect(stored.rate_limit).toBe(rate);
            expect(stored.expires_at).toBe('2099-02-28T21:59:59.123Z');
        }
    });

    it('malformed revocation and list identifiers return controlled errors', async () => {
        expect((await api('DELETE', '/api/v1/keys/not-a-uuid', admin)).status).toBe(400);
        expect((await api('DELETE', `/api/v1/keys/${randomUUID()}`, admin)).status).toBe(404);
        expect((await api('GET', '/api/v1/keys?agent_id=not-a-uuid', admin)).status).toBe(400);
    });
});
