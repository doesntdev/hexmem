import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';
import { openSync, closeSync, readFileSync, writeFileSync, statSync, existsSync, unlinkSync, symlinkSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { once } from 'node:events';
import { setTimeout as delay } from 'node:timers/promises';

// Runs inside the isolated runtime namespace, against actual built/installed code.
const root = process.env.HEXMEM_ARTIFACT_ROOT || '/app';
const { Pool } = createRequire(join(root, 'package.json'))('pg');
const pool = new Pool({ connectionString: process.env.DATABASE_URL, max: 2 });
const checks = [];
const secrets = [];
const privateFiles = [];
let server;
let serverExit;
let serverFd;
const base = 'http://127.0.0.1:3400';
const adminEntry = join(root, 'dist/src/admin.js');
function command(entry, args = [], extra = {}) {
    const child = spawn(process.execPath, [entry, ...args], { cwd: root, env: { ...process.env, ...extra }, stdio: ['ignore', 'pipe', 'pipe'] });
    let output = '';
    for (const stream of [child.stdout, child.stderr]) stream.on('data', data => { output += data; if (output.length > 1048576) child.kill('SIGKILL'); });
    const timeout = setTimeout(() => child.kill('SIGKILL'), 15000);
    return once(child, 'exit').then(([code, signal]) => ({ code, signal, output })).finally(() => clearTimeout(timeout));
}
async function request(method, path, key, body) {
    const r = await fetch(base + path, {
        method, headers: { ...(key ? { Authorization: `Bearer ${key}` } : {}), ...(body ? { 'Content-Type': 'application/json' } : {}) },
        body: body ? JSON.stringify(body) : undefined, signal: AbortSignal.timeout(3000),
    });
    const text = await r.text();
    return { status: r.status, data: text ? JSON.parse(text) : null };
}
function secretFree(text) {
    for (const value of secrets) assert.ok(!text.includes(value), 'A credential reached process output');
}
async function npmStartSmoke() {
    const fd = openSync('/audit/npm-start.log', 'w', 0o600);
    const launcher = spawn('npm', ['start', '--silent'], { cwd: root, env: process.env, detached: true, stdio: ['ignore', fd, fd] });
    const exited = once(launcher, 'exit');
    const signalGroup = signal => { try { process.kill(-launcher.pid, signal); } catch (error) { if (error.code !== 'ESRCH') throw error; } };
    try {
        let ready = false;
        for (let i = 0; i < 100; i++) {
            if (launcher.exitCode !== null) break;
            try { if ((await request('GET', '/health')).status === 200) { ready = true; break; } } catch {}
            await delay(100);
        }
        assert.ok(ready, 'npm start did not launch the installed production service');
    } finally {
        signalGroup('SIGTERM');
        const kill = setTimeout(() => signalGroup('SIGKILL'), 10000);
        try { await exited; } finally { clearTimeout(kill); closeSync(fd); }
        // Parent-wrapper exit is insufficient: the real listener must be gone too.
        let open = true;
        for (let i = 0; i < 30; i++) {
            try { await request('GET', '/health'); } catch { open = false; break; }
            await delay(50);
        }
        assert.equal(open, false, 'npm start left a service child/listener alive');
        secretFree(readFileSync('/audit/npm-start.log', 'utf8'));
    }
}
async function stopServer() {
    if (!server) return;
    if (server.exitCode === null && server.signalCode === null) server.kill('SIGTERM');
    const timeout = setTimeout(() => server.kill('SIGKILL'), 10000);
    const [code, signal] = await serverExit;
    clearTimeout(timeout);
    server = undefined;
    if (serverFd !== undefined) { closeSync(serverFd); serverFd = undefined; }
    assert.equal(signal, null, 'Server did not stop gracefully');
    assert.equal(code, 0, 'Server shutdown failed');
}
try {
    const migrations = await command(join(root, 'dist/src/db/migrate.js'));
    assert.equal(migrations.code, 0, 'Compiled migration command failed');
    const applied = (await pool.query('SELECT name FROM _migrations ORDER BY name')).rows.map(row => row.name);
    assert.deepEqual(applied, readdirSync(join(root, 'dist/migrations')).filter(name => name.endsWith('.sql')).sort());
    checks.push('compiled migrations applied all packaged SQL assets');

    const protectedPath = '/audit/protected-output.txt';
    privateFiles.push(protectedPath);
    writeFileSync(protectedPath, 'existing file stays unchanged', { mode: 0o600 });
    const refused = await command(adminEntry, ['bootstrap', '--output', protectedPath]);
    assert.equal(refused.code, 1);
    assert.equal(readFileSync(protectedPath, 'utf8'), 'existing file stays unchanged');
    const symlink = '/audit/protected-output-link';
    symlinkSync(protectedPath, symlink);
    assert.equal((await command(adminEntry, ['bootstrap', '--output', symlink])).code, 1);
    assert.equal(readFileSync(protectedPath, 'utf8'), 'existing file stays unchanged');
    unlinkSync(symlink);
    assert.equal((await pool.query('SELECT COUNT(*)::int AS n FROM api_keys')).rows[0].n, 0);
    checks.push('bootstrap refuses existing files and symlinks without a key row');

    const failedPath = '/audit/rolled-back-admin.key';
    privateFiles.push(failedPath);
    await pool.query(`CREATE FUNCTION artifact_reject_key() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN RAISE EXCEPTION 'artifact rollback fixture'; END $$`);
    await pool.query('CREATE TRIGGER artifact_reject_key BEFORE INSERT ON api_keys FOR EACH ROW EXECUTE FUNCTION artifact_reject_key()');
    try {
        const failed = await command(adminEntry, ['bootstrap', '--output', failedPath]);
        assert.equal(failed.code, 1);
        assert.ok(!existsSync(failedPath), 'Uncommitted credential file survived failed issuance');
        assert.equal((await pool.query('SELECT COUNT(*)::int AS n FROM api_keys')).rows[0].n, 0);
        assert.ok(!/hxm_[0-9a-f]{32}/.test(failed.output), 'Failed issuance printed a raw credential');
    } finally {
        await pool.query('DROP TRIGGER artifact_reject_key ON api_keys');
        await pool.query('DROP FUNCTION artifact_reject_key()');
    }
    checks.push('failed bootstrap INSERT rolls back authority and removes only its private output');

    // Force both real bootstrap processes to overlap at their table lock.
    const hold = await pool.connect();
    const paths = ['/audit/admin-a.key', '/audit/admin-b.key'];
    privateFiles.push(...paths);
    let results;
    try {
        await hold.query('BEGIN');
        await hold.query('LOCK TABLE api_keys IN SHARE MODE');
        const pending = paths.map(path => command(adminEntry, ['bootstrap', '--output', path]));
        let waiting = 0;
        for (let i = 0; i < 100; i++) {
            await hold.query('SELECT pg_stat_clear_snapshot()');
            waiting = (await hold.query(`SELECT COUNT(*)::int AS n FROM pg_stat_activity
                WHERE datname = current_database() AND wait_event_type = 'Lock'
                AND query = 'LOCK TABLE api_keys IN SHARE ROW EXCLUSIVE MODE'`)).rows[0].n;
            if (waiting === 2) break;
            await delay(20);
        }
        await hold.query('COMMIT');
        results = await Promise.all(pending);
        assert.equal(waiting, 2, 'Bootstrap processes did not demonstrate overlap');
    } finally { await hold.query('ROLLBACK'); hold.release(); }
    assert.deepEqual(results.map(r => r.code).sort(), [0, 1]);
    const winner = paths[results.findIndex(r => r.code === 0)];
    const admin = readFileSync(winner, 'utf8').trim();
    secrets.push(admin);
    assert.ok(/^hxm_[0-9a-f]{32}$/.test(admin), 'Private output did not contain a generated credential');
    assert.equal(statSync(winner).mode & 0o777, 0o600);
    for (const result of results) secretFree(result.output);
    assert.equal((await pool.query('SELECT COUNT(*)::int AS n FROM api_keys')).rows[0].n, 1);
    const againPath = '/audit/admin-again.key';
    assert.equal((await command(adminEntry, ['bootstrap', '--output', againPath])).code, 1);
    assert.ok(!existsSync(againPath));
    checks.push('concurrent first-admin bootstrap creates exactly one private 0600 credential; rerun refused');

    const imported = await command('--input-type=module', ['-e', `
        await import('./dist/src/app.js'); await import('./dist/src/server.js');
        await import('./dist/src/admin.js'); await import('./dist/src/cli.js'); await import('./dist/src/db/migrate.js');
        await import('hexmem'); console.log('imports-safe');
    `], { DATABASE_URL: '', DOTENV_CONFIG_PATH: '/dev/null' });
    assert.equal(imported.code, 0);
    assert.equal(imported.output.trim(), 'imports-safe');
    checks.push('server/application/admin/migration/SDK imports do not start processes or require configuration');

    serverFd = openSync('/audit/server.log', 'w', 0o600);
    server = spawn(process.execPath, [join(root, 'dist/src/server.js')], { cwd: root, env: process.env, stdio: ['ignore', serverFd, serverFd] });
    serverExit = once(server, 'exit');
    let health;
    for (let i = 0; i < 100; i++) {
        if (server.exitCode !== null) break;
        try { health = await request('GET', '/health'); if (health.status === 200) break; } catch {}
        await delay(100);
    }
    assert.equal(health?.status, 200, 'Compiled production server never became ready');
    assert.equal(health.data.db, 'connected');
    assert.equal((await request('GET', '/api/v1/agents')).status, 401);
    assert.equal((await request('GET', '/api/v1/agents', 'hexmem_dev_key')).status, 401, 'Development bypass was accepted in production');
    const agent = await request('POST', '/api/v1/agents', admin, { slug: 'artifact-fixture', display_name: 'Artifact fixture' });
    assert.equal(agent.status, 201);
    const ordinary = await request('POST', '/api/v1/keys', admin, { name: 'Artifact reader', agent_id: agent.data.id, permissions: ['read'] });
    assert.equal(ordinary.status, 201);
    secrets.push(ordinary.data.key);
    assert.equal((await request('POST', '/api/v1/keys', ordinary.data.key, { name: 'Forbidden' })).status, 403);
    checks.push('compiled production readiness, real bootstrap auth and F02 denial');

    const sdk = await command('--input-type=module', ['-e', `
        import {HexMem} from 'hexmem';
        const mem=new HexMem({baseUrl:'${base}',apiKey:process.env.ARTIFACT_TEST_KEY,agentId:'${agent.data.id}'});
        const fact=await mem.storeFact({content:'Built package stores real data'});
        const reread=await mem.getFact(fact.id);
        if(reread.content!=='Built package stores real data')throw new Error('SDK persistence failed');
        console.log('sdk-live-ok');
    `], { ARTIFACT_TEST_KEY: admin });
    assert.equal(sdk.code, 0);
    assert.equal(sdk.output.trim(), 'sdk-live-ok');
    secretFree(sdk.output);
    const cli = await command(join(root, 'dist/src/cli.js'), ['agents'], { HEXMEM_API_KEY: ordinary.data.key, HEXMEM_URL: base });
    assert.equal(cli.code, 0);
    assert.ok(cli.output.includes('artifact-fixture'));
    secretFree(cli.output);
    checks.push('built public SDK write/read and compiled CLI authenticated read');

    await stopServer();
    let open = true;
    try { await request('GET', '/health'); } catch { open = false; }
    assert.equal(open, false, 'Listener survived process shutdown');
    await npmStartSmoke();
    checks.push('installed npm start reaches readiness and cleans its process group/listener');
    const broken = await command(join(root, 'dist/src/server.js'), [], { DATABASE_URL: 'postgres://hexmem@127.0.0.1:1/no-database' });
    assert.equal(broken.code, 1);
    secretFree(broken.output);
    secretFree(readFileSync('/audit/server.log', 'utf8'));
    checks.push('SIGTERM drains server and listener; failed startup exits nonzero');
    writeFileSync('/audit/runtime-receipt.json', JSON.stringify({ node: process.version, uid: process.getuid(), checks }, null, 2));
    console.log(JSON.stringify({ checksPassed: checks.length, node: process.version, uid: process.getuid() }));
} finally {
    try { await stopServer(); }
    finally {
        try { await pool.end(); }
        finally { for (const path of privateFiles) if (existsSync(path)) unlinkSync(path); }
    }
}
