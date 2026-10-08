import type { FastifyInstance } from 'fastify';
import { query } from '../db/connection.js';
import { createApiKey } from '../services/auth.js';
import { ApiKeyInputError, parseApiKeyInput } from '../services/api-key-input.js';

export async function keyRoutes(app: FastifyInstance): Promise<void> {
    // The central route policy permits only global administrators on every key route.
    app.post('/api/v1/keys', async (request, reply) => {
        let input;
        try {
            input = parseApiKeyInput(request.body);
        } catch (error) {
            if (!(error instanceof ApiKeyInputError)) throw error;
            return reply.code(400).send({ error: error.message });
        }
        let result;
        try {
            result = await createApiKey(input);
        } catch (error) {
            // The FK is authoritative, including a concurrent agent deletion.
            if ((error as { code?: string }).code !== '23503') throw error;
            return reply.code(404).send({ error: 'Agent not found' });
        }
        return reply.header('Cache-Control', 'no-store').code(201).send({
            id: result.id,
            key: result.key,
            prefix: result.prefix,
            name: input.name,
            message: 'Save this key now — it will not be shown again.',
        });
    });

    // Explicit projection: raw keys and stored hashes are never metadata.
    app.get('/api/v1/keys', async (request, reply) => {
        const { agent_id } = request.query as { agent_id?: string };
        const { rows } = await query(
            `SELECT id, key_prefix, name, agent_id, permissions, rate_limit,
              expires_at, last_used_at, created_at, revoked_at
       FROM api_keys
       ${agent_id ? 'WHERE agent_id = $1' : ''}
       ORDER BY created_at DESC`,
            agent_id ? [agent_id] : [],
        );
        return reply.header('Cache-Control', 'no-store').send({ keys: rows, total: rows.length });
    });

    app.delete('/api/v1/keys/:id', async (request, reply) => {
        const { id } = request.params as { id: string };
        const { rowCount } = await query(
            'UPDATE api_keys SET revoked_at = NOW() WHERE id = $1 AND revoked_at IS NULL',
            [id],
        );
        if (rowCount === 0) {
            return reply.code(404).send({ error: 'Key not found or already revoked' });
        }
        return reply.header('Cache-Control', 'no-store').send({ message: 'Key revoked successfully' });
    });
}
