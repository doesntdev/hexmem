#!/usr/bin/env node
/** Exercise the real compiled migration operator command on unique disposable DBs.
 * node tools/verify-migrations.mjs <new-output-directory> [case names]
 */
import { spawnSync } from 'node:child_process';
import { mkdirSync, writeFileSync, readFileSync } from 'node:fs';
import { dirname, resolve, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { randomUUID } from 'node:crypto';
import { setTimeout as delay } from 'node:timers/promises';
import assert from 'node:assert/strict';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const output = resolve(process.argv[2] || join(root, '.verification', `migrations-${randomUUID()}`));
mkdirSync(output, { recursive: true });
const id = randomUUID().slice(0, 12);
const database = `hexmem-migrations-db-${id}`;
const runtime = `hexmem-migrations-test-${id}`;
const owned = [];
let cleaned = false;
function run(command, args, timeout = 60000) {
    const result = spawnSync(command, args, { cwd: root, encoding: 'utf8', timeout, maxBuffer: 8 * 1024 * 1024 });
    if (result.error) throw result.error;
    return { code: result.status ?? 1, output: (result.stdout || '') + (result.stderr || '') };
}
function checked(command, args) {
    const result = run(command, args);
    assert.equal(result.code, 0, `Verifier ${command} ${args[0]} failed: ${result.output}`);
    return result;
}
function cleanup() {
    if (cleaned) return;
    cleaned = true;
    for (const name of [...owned].reverse()) { try { run('podman', ['rm', '--force', '--time', '5', name]); } catch {} }
}
process.once('SIGINT', () => { cleanup(); process.exit(130); });
process.once('SIGTERM', () => { cleanup(); process.exit(143); });
try {
    checked('npm', ['run', 'build']);
    owned.push(database);
    checked('podman', ['run', '--detach', '--rm', '--name', database, '--label', `hexmem.migrations=${id}`,
        '--network', 'none', '--memory', '768m', '--cpus', '2', '--tmpfs', '/var/lib/postgresql/data:rw,size=512m',
        '-e', 'POSTGRES_USER=hexmem', '-e', 'POSTGRES_DB=hexmem', '-e', 'POSTGRES_HOST_AUTH_METHOD=trust',
        'docker.io/pgvector/pgvector:pg16']);
    let ready = false;
    for (let i = 0; i < 40; i++) {
        if (run('podman', ['exec', database, 'pg_isready', '-h', '127.0.0.1', '-U', 'hexmem', '-d', 'hexmem']).code === 0) { ready = true; break; }
        await delay(250);
    }
    assert.ok(ready, 'Disposable migration database not ready');
    owned.push(runtime);
    const result = run('podman', ['run', '--name', runtime, '--label', `hexmem.migrations=${id}`,
        '--network', `container:${database}`, '--userns=keep-id', '--memory', '1g', '--cpus', '2',
        '-v', `${root}:/app:ro`, '-v', `${output}:/audit:rw`, '-w', '/app',
        '-e', 'DATABASE_URL=postgres://hexmem@127.0.0.1:5432/hexmem', '-e', 'HEXMEM_TEST_DISPOSABLE=1',
        '-e', 'DOTENV_CONFIG_PATH=/dev/null', '-e', 'NODE_ENV=production', '-e', 'GEMINI_API_KEY=', '-e', 'OPENAI_API_KEY=', '-e', 'TMPDIR=/audit',
        'docker.io/library/node:24.15.0-bookworm-slim', 'node', 'tests/migrations/checks.mjs', ...process.argv.slice(3)], 240000);
    writeFileSync(join(output, 'verifier.log'), result.output);
    const receipts = JSON.parse(readFileSync(join(output, 'migration-results.json'), 'utf8'));
    assert.ok(receipts.cases.length > 0, 'Zero migration cases cannot establish acceptance');
    process.exitCode = result.code;
    console.log(JSON.stringify({ output, ...receipts }));
} finally {
    cleanup();
    const remaining = checked('podman', ['ps', '-a', '--filter', `label=hexmem.migrations=${id}`, '--format=json']);
    assert.deepEqual(JSON.parse(remaining.output || '[]'), [], 'Owned migration containers remain');
}
