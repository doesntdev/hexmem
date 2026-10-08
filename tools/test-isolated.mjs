#!/usr/bin/env node
/** Run real API tests against an ephemeral, network-isolated PostgreSQL service.
 * Usage: node tools/test-isolated.mjs [test files] [--output-dir path] [--provider-fixture]
 * Requires npm ci and rootless Podman. No host ports or real inference credentials.
 * --provider-fixture explicitly uses a test transport; it never proves model quality.
 */
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { dirname, resolve, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { randomUUID } from 'node:crypto';
import { setTimeout as delay } from 'node:timers/promises';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const fixtureIndex = args.indexOf('--provider-fixture');
const providerFixture = fixtureIndex >= 0;
if (providerFixture) args.splice(fixtureIndex, 1);
const outputFlag = args.indexOf('--output-dir');
let outputDir;
if (outputFlag >= 0) {
    if (!args[outputFlag + 1]) throw new Error('--output-dir requires a path');
    outputDir = resolve(args[outputFlag + 1]);
    args.splice(outputFlag, 2);
}
const files = args.length ? args : ['tests'];
if (files.some(file => {
    const target = resolve(root, file);
    return file.startsWith('-') || (target !== join(root, 'tests') && !target.startsWith(join(root, 'tests') + '/')) || !existsSync(target);
})) {
    throw new Error('Pass existing paths under tests/; arbitrary commands/options are not accepted');
}
if (!existsSync(join(root, 'node_modules/vitest/vitest.mjs'))) throw new Error('Run npm ci first');
outputDir ??= join(root, '.verification', `isolated-${Date.now()}-${randomUUID().slice(0, 8)}`);
mkdirSync(outputDir, { recursive: true });
const id = randomUUID().slice(0, 12);
const db = `hexmem-test-db-${id}`;
const app = `hexmem-test-api-${id}`;
const owned = [];
let cleaned = false;
function run(argv, timeout = 60000) {
    const result = spawnSync('podman', argv, { cwd: root, encoding: 'utf8', timeout, maxBuffer: 8 * 1024 * 1024 });
    if (result.error) throw result.error;
    return { status: result.status ?? 1, output: (result.stdout || '') + (result.stderr || '') };
}
function checked(argv) {
    const result = run(argv);
    if (result.status !== 0) throw new Error(`Podman ${argv[0]} failed: ${result.output}`);
    return result;
}
function cleanup() {
    if (cleaned) return;
    cleaned = true;
    if (owned.includes(app)) {
        try { writeFileSync(join(outputDir, 'server.log'), run(['logs', app]).output); } catch {}
    }
    for (const name of [...owned].reverse()) {
        try { run(['rm', '--force', '--time', '5', name]); } catch {}
    }
}
process.once('SIGINT', () => { cleanup(); process.exit(130); });
process.once('SIGTERM', () => { cleanup(); process.exit(143); });

async function ready(name, argv, label) {
    for (let attempt = 0; attempt < 40; attempt++) {
        const result = run(['exec', name, ...argv], 10000);
        if (result.status === 0) return;
        await delay(250);
    }
    throw new Error(`${label} did not become ready`);
}

try {
    owned.push(db);
    checked(['run', '--detach', '--rm', '--name', db, '--label', `hexmem.test=${id}`,
        '--network', 'none', '--memory', '768m', '--cpus', '2',
        '--tmpfs', '/var/lib/postgresql/data:rw,size=512m',
        '-e', 'POSTGRES_USER=hexmem', '-e', 'POSTGRES_DB=hexmem', '-e', 'POSTGRES_HOST_AUTH_METHOD=trust',
        'docker.io/pgvector/pgvector:pg16']);
    await ready(db, ['pg_isready', '-h', '127.0.0.1', '-U', 'hexmem', '-d', 'hexmem'], 'PostgreSQL');
    owned.push(app);
    checked(['run', '--detach', '--rm', '--name', app, '--label', `hexmem.test=${id}`,
        '--network', `container:${db}`, '--memory', '1g', '--cpus', '2',
        '-v', `${root}:/app:rw`, '-v', `${outputDir}:/audit:rw`, '-w', '/app',
        '-e', 'DATABASE_URL=postgres://hexmem@127.0.0.1:5432/hexmem',
        '-e', 'NODE_ENV=development', '-e', 'HEXMEM_DEV_KEY=hexmem_dev_key',
        '-e', 'DOTENV_CONFIG_PATH=/dev/null', '-e', 'OPENAI_API_KEY=',
        '-e', 'EMBEDDING_PROVIDER=gemini', '-e', 'TMPDIR=/audit', '-e', 'PORT=3400',
        '-e', `GEMINI_API_KEY=${providerFixture ? 'isolated-transport-fixture' : ''}`,
        'docker.io/library/node:24.15.0-bookworm-slim',
        ...(providerFixture
            ? ['node', '--import', './tests/provider-fixture.mjs', '--import', 'tsx', 'src/server.ts']
            : ['node', 'node_modules/tsx/dist/cli.mjs', 'src/server.ts'])]);
    await ready(app, ['node', '--input-type=module', '-e',
        'const r=await fetch("http://127.0.0.1:3400/health",{signal:AbortSignal.timeout(2000)});if(r.status!==200)process.exitCode=1;'], 'HexMem API');
    const result = run(['exec', '-e', 'HEXMEM_TEST_DISPOSABLE=1',
        '-e', 'HEXMEM_TEST_DATABASE_URL=postgres://hexmem@127.0.0.1:5432/hexmem',
        ...(providerFixture ? ['-e', 'HEXMEM_TEST_PROVIDER_FIXTURE=1'] : []),
        app, 'node', 'node_modules/vitest/vitest.mjs', 'run', ...files,
        '--no-file-parallelism', '--reporter=json', '--outputFile=/audit/results.json'], 180000);
    writeFileSync(join(outputDir, 'test.log'), result.output);
    process.exitCode = result.status;
    console.log(`Tests exit ${result.status}; evidence: ${outputDir}`);
} catch (error) {
    process.exitCode = 1;
    console.error(error.message);
} finally {
    cleanup();
    const remaining = run(['ps', '-a', '--filter', `label=hexmem.test=${id}`, '--format=json']);
    if (remaining.status !== 0 || JSON.parse(remaining.output || '[]').length !== 0) {
        process.exitCode = 1;
        console.error('Owned test containers were not fully removed');
    }
}
