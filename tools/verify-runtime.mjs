#!/usr/bin/env node
/** Exercise a real installed package OR built container image in disposable PG.
 * Usage: node tools/verify-runtime.mjs <consumer-dir|image:name> <new-output-dir> [node-image]
 * No host ports, real credentials, inference providers or production data.
 */
import { spawnSync } from 'node:child_process';
import { mkdirSync, writeFileSync, existsSync } from 'node:fs';
import { dirname, resolve, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { randomUUID } from 'node:crypto';
import { setTimeout as delay } from 'node:timers/promises';
import assert from 'node:assert/strict';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const target = process.argv[2];
if (!target || !process.argv[3]) throw new Error('Target and dedicated output directory are required');
const output = resolve(process.argv[3]);
mkdirSync(output, { recursive: true });
const imageMode = target.startsWith('image:');
const consumer = imageMode ? undefined : resolve(target);
if (consumer && !existsSync(join(consumer, 'node_modules/hexmem/dist/src/server.js'))) throw new Error('Install the verified npm tarball first');
const image = imageMode ? target.slice('image:'.length) : (process.argv[4] || 'docker.io/library/node:24.15.0-bookworm-slim');
const id = randomUUID().slice(0, 12);
const database = `hexmem-artifact-db-${id}`;
const runtime = `hexmem-artifact-runtime-${id}`;
const owned = [];
let cleaned = false;
function run(args, timeout = 60000) {
    const result = spawnSync('podman', args, { cwd: root, encoding: 'utf8', timeout, maxBuffer: 8 * 1024 * 1024 });
    if (result.error) throw result.error;
    return { code: result.status ?? 1, output: (result.stdout || '') + (result.stderr || '') };
}
function checked(args, timeout) {
    const result = run(args, timeout);
    assert.equal(result.code, 0, `Podman ${args[0]} failed: ${result.output}`);
    return result;
}
function cleanup() {
    if (cleaned) return;
    cleaned = true;
    for (const name of [...owned].reverse()) { try { run(['rm', '--force', '--time', '5', name]); } catch {} }
}
process.once('SIGINT', () => { cleanup(); process.exit(130); });
process.once('SIGTERM', () => { cleanup(); process.exit(143); });
try {
    owned.push(database);
    checked(['run', '--detach', '--rm', '--name', database, '--label', `hexmem.artifact=${id}`,
        '--network', 'none', '--memory', '768m', '--cpus', '2', '--tmpfs', '/var/lib/postgresql/data:rw,size=512m',
        '-e', 'POSTGRES_USER=hexmem', '-e', 'POSTGRES_DB=hexmem', '-e', 'POSTGRES_HOST_AUTH_METHOD=trust',
        'docker.io/pgvector/pgvector:pg16']);
    let ready = false;
    for (let attempt = 0; attempt < 40; attempt++) {
        if (run(['exec', database, 'pg_isready', '-h', '127.0.0.1', '-U', 'hexmem', '-d', 'hexmem']).code === 0) { ready = true; break; }
        await delay(250);
    }
    assert.ok(ready, 'Disposable database was not ready');
    owned.push(runtime);
    const result = run(['run', '--name', runtime, '--label', `hexmem.artifact=${id}`,
        '--network', `container:${database}`, '--userns=keep-id', '--memory', '768m', '--cpus', '2',
        '-v', `${output}:/audit:rw`, '-v', `${join(root, 'tests/artifacts')}:/checks:ro`,
        ...(consumer ? ['-v', `${consumer}:/consumer:ro`, '-w', '/consumer/node_modules/hexmem', '-e', 'HEXMEM_ARTIFACT_ROOT=/consumer/node_modules/hexmem'] : []),
        '-e', 'DATABASE_URL=postgres://hexmem@127.0.0.1:5432/hexmem', '-e', 'NODE_ENV=production',
        '-e', 'DOTENV_CONFIG_PATH=/dev/null', '-e', 'GEMINI_API_KEY=', '-e', 'OPENAI_API_KEY=',
        '-e', 'HEXMEM_DEV_KEY=hexmem_dev_key', '-e', 'EMBEDDING_PROVIDER=gemini', '-e', 'PORT=3400', '-e', 'TMPDIR=/audit',
        image, 'node', '/checks/runtime-probe.mjs'], 180000);
    writeFileSync(join(output, 'runtime.log'), result.output);
    assert.equal(result.code, 0, 'Artifact runtime probe failed; see runtime.log');
    if (imageMode) {
        const inspected = JSON.parse(checked(['image', 'inspect', image]).output)[0];
        assert.equal(inspected.Config.User, 'node', 'Production image must default to the unprivileged node user');
        assert.deepEqual(inspected.Config.Cmd, ['node', 'dist/src/server.js']);
        // Exercise the actual image CMD, not only the probe's child invocation.
        checked(['rm', runtime]);
        checked(['run', '--detach', '--name', runtime, '--label', `hexmem.artifact=${id}`,
            '--network', `container:${database}`, '--userns=keep-id',
            '-e', 'DATABASE_URL=postgres://hexmem@127.0.0.1:5432/hexmem',
            '-e', 'DOTENV_CONFIG_PATH=/dev/null', '-e', 'GEMINI_API_KEY=', '-e', 'OPENAI_API_KEY=', image]);
        let healthy = false;
        for (let attempt = 0; attempt < 60; attempt++) {
            const result = run(['exec', runtime, 'node', '--input-type=module', '-e',
                'const r=await fetch("http://127.0.0.1:3400/health",{signal:AbortSignal.timeout(1000)});if(r.status!==200)process.exitCode=1;']);
            if (result.code === 0) { healthy = true; break; }
            await delay(100);
        }
        assert.ok(healthy, 'Default container command did not become ready');
        writeFileSync(join(output, 'default-command.log'), checked(['logs', runtime]).output);
        checked(['stop', '--time', '10', runtime]);
        const state = JSON.parse(checked(['inspect', runtime]).output)[0];
        assert.equal(state.State.ExitCode, 0, 'Default image command did not stop cleanly');
        writeFileSync(join(output, 'image-receipt.json'), JSON.stringify({
            image, id: inspected.Id, user: inspected.Config.User, command: inspected.Config.Cmd,
            defaultCommandReadiness: 'passed', defaultCommandShutdown: 'exit 0',
        }, null, 2));
    }
    console.log(`Artifact runtime verified; receipt: ${join(output, 'runtime-receipt.json')}`);
} finally {
    cleanup();
    const remaining = checked(['ps', '-a', '--filter', `label=hexmem.artifact=${id}`, '--format=json']);
    assert.deepEqual(JSON.parse(remaining.output || '[]'), [], 'Owned artifact containers remain');
}
