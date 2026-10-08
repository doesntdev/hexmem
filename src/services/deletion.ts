import type { FastifyReply, FastifyRequest } from 'fastify';
import { getPool } from '../db/connection.js';
import { getAuth } from './auth.js';

type DeletableTable = 'facts' | 'decisions' | 'tasks' | 'events' | 'projects';
const DEPENDENTS: Record<DeletableTable, ReadonlyArray<readonly [string, string]>> = {
    facts: [['facts', 'superseded_by']],
    decisions: [],
    tasks: [['tasks', 'blocked_by']],
    events: [['events', 'caused_by']],
    projects: [['tasks', 'project_id'], ['decisions', 'project_id'], ['events', 'project_id']],
};

/** A parent delete must not mutate a foreign legacy child through ON DELETE SET NULL.
 * Lock the target first: concurrent FK insert/update checks need KEY SHARE, which
 * conflicts with this UPDATE lock. Check dependents in a fresh READ COMMITTED
 * statement and delete on the same client, holding the lock until commit.
 */
export async function deleteOwnedMemory(
    table: DeletableTable, request: FastifyRequest, reply: FastifyReply,
): Promise<unknown> {
    const { id } = request.params as { id: string };
    const { agentId } = getAuth(request);
    const client = await getPool().connect();
    try {
        await client.query('BEGIN ISOLATION LEVEL READ COMMITTED');
        const { rows } = await client.query<{ agent_id: string }>(
            `SELECT agent_id FROM ${table} WHERE id = $1
             AND ($2::uuid IS NULL OR agent_id = $2) FOR UPDATE`, [id, agentId],
        );
        if (rows.length === 0) {
            await client.query('ROLLBACK');
            return reply.code(404).send({ error: 'Resource not found' });
        }
        const checks = DEPENDENTS[table].map(([child, column]) =>
            `EXISTS (SELECT 1 FROM ${child} WHERE ${column} = $1 AND agent_id <> $2)`,
        );
        if (checks.length) {
            const { rows: dependent } = await client.query<{ unsafe: boolean }>(
                `SELECT (${checks.join(' OR ')}) AS unsafe`, [id, rows[0].agent_id],
            );
            if (dependent[0].unsafe) {
                await client.query('ROLLBACK');
                return reply.code(409).send({ error: 'Resource has incompatible related records' });
            }
        }
        await client.query(`DELETE FROM ${table} WHERE id = $1`, [id]);
        await client.query('COMMIT');
        return reply.code(204).send();
    } catch (error) {
        await client.query('ROLLBACK');
        throw error;
    } finally {
        client.release();
    }
}
