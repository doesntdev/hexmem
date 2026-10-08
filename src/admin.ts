#!/usr/bin/env node
import { open, unlink } from 'node:fs/promises';
import type { FileHandle } from 'node:fs/promises';
import { resolve, dirname } from 'node:path';
import { getPool, closePool } from './db/connection.js';
import { generateRawKey } from './services/auth.js';
import { parseApiKeyInput } from './services/api-key-input.js';
import { isMainModule } from './runtime.js';

/** Local operator-only first-admin bootstrap. No HTTP route or shared secret. */
async function bootstrap(output: string, name: string): Promise<void> {
    if (process.platform === 'win32') throw new Error('Bootstrap requires POSIX private-file permissions; use a trusted Linux operator environment.');
    const input = parseApiKeyInput({ name, permissions: ['admin'], agent_id: null });
    const client = await getPool().connect();
    let file: FileHandle | undefined;
    let ownsOutput = false;
    let commitAttempted = false;
    try {
        await client.query('BEGIN ISOLATION LEVEL READ COMMITTED');
        // Serialize against both another bootstrap and ordinary API key writes.
        await client.query('LOCK TABLE api_keys IN SHARE ROW EXCLUSIVE MODE');
        const { rows } = await client.query<{ exists: boolean }>(`SELECT EXISTS (
            SELECT 1 FROM api_keys WHERE agent_id IS NULL AND 'admin' = ANY(permissions)
            AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > NOW())
        ) AS exists`);
        if (rows[0].exists) throw new Error('An active global administrator already exists; bootstrap refused.');
        const key = generateRawKey();
        // wx refuses an existing file/symlink. Explicit mode prevents permission drift.
        file = await open(output, 'wx', 0o600);
        ownsOutput = true;
        await file.writeFile(`${key.rawKey}\n`);
        await file.sync();
        await file.close();
        file = undefined;
        const directory = await open(dirname(output), 'r');
        try { await directory.sync(); } finally { await directory.close(); }
        // File contents and directory entry are synced before database authority.
        await client.query(`INSERT INTO api_keys
            (key_hash, key_prefix, name, agent_id, permissions, rate_limit, expires_at)
            VALUES ($1, $2, $3, NULL, $4, $5, NULL)`,
        [key.keyHash, key.keyPrefix, input.name, input.permissions, input.rateLimit]);
        commitAttempted = true;
        await client.query('COMMIT');
        console.log(`Administrator created. Credential saved to ${output}`);
    } catch (error) {
        await client.query('ROLLBACK').catch(() => {});
        if (ownsOutput && !commitAttempted) {
            try { await file?.close(); }
            finally { file = undefined; await unlink(output); }
        }
        // A COMMIT transport failure can be ambiguous: preserve the private file.
        if (commitAttempted) {
            throw new Error(`Bootstrap outcome uncertain. Private credential file retained at ${output}; inspect database metadata before retrying.`);
        }
        if ((error as { code?: string }).code === 'EEXIST') throw new Error('Output already exists; bootstrap refused.');
        if (error instanceof Error && error.message.startsWith('An active global')) throw error;
        throw new Error('Bootstrap failed. Check schema, database access, and private output directory.');
    } finally {
        try { await file?.close(); }
        finally { client.release(); }
    }
}

async function main(): Promise<void> {
    const args = process.argv.slice(2);
    if (!args.length || args[0] === 'help' || args[0] === '--help') {
        console.log('Usage: hexmem-admin bootstrap --output <new-private-file> [--name <label>]\nApply migrations first. Bootstrap refuses an active global admin and never prints the key.');
        return;
    }
    if (args[0] !== 'bootstrap') throw new Error('Unknown administrator command.');
    let output: string | undefined;
    let name = 'bootstrap-admin';
    const seen = new Set<string>();
    for (let i = 1; i < args.length; i += 2) {
        const flag = args[i];
        const value = args[i + 1];
        if (!['--output', '--name'].includes(flag) || seen.has(flag) || !value || value.startsWith('--')) {
            throw new Error('Usage: hexmem-admin bootstrap --output <new-private-file> [--name <label>]');
        }
        seen.add(flag);
        if (flag === '--output') output = resolve(value);
        else name = value;
    }
    if (!output) throw new Error('--output is required; credentials are never printed.');
    await bootstrap(output, name);
}

if (isMainModule(import.meta.url)) {
    main().catch(error => {
        console.error(error instanceof Error ? error.message : 'Administrator command failed.');
        process.exitCode = 1;
    }).finally(closePool);
}
