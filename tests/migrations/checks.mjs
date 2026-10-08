import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdir, cp, writeFile, readFile, appendFile, symlink, unlink, readdir } from 'node:fs/promises';
import { join } from 'node:path';
import { createRequire } from 'node:module';
import { createHash, randomUUID } from 'node:crypto';
import { once } from 'node:events';

const base = process.env.DATABASE_URL;
if (process.env.HEXMEM_TEST_DISPOSABLE !== '1' || base !== 'postgres://hexmem@127.0.0.1:5432/hexmem') {
    throw new Error('Use the isolated migration verifier; no developer databases are permitted');
}
const { Pool } = createRequire('/app/package.json')('pg');
const admin = new Pool({ connectionString: base, max: 1 });
const cases = [];
const selected = new Set(process.argv.slice(2));
const runtimeRoles = [];
const activeServers = new Set();

async function artifact(directory) {
    await mkdir(directory, { recursive: true });
    await cp('/app/dist/src', join(directory, 'dist/src'), { recursive: true });
    await cp('/app/dist/migrations', join(directory, 'dist/migrations'), { recursive: true });
    await writeFile(join(directory, 'package.json'), '{"type":"module"}');
    await symlink('/app/node_modules', join(directory, 'node_modules'));
    return directory;
}
function migrate(root, url, options = {}) {
    const child = spawn(process.execPath, [join(root, 'dist/src/db/migrate.js')], {
        cwd: root, stdio: ['ignore', 'pipe', 'pipe'],
        env: { ...process.env, DATABASE_URL: url, DOTENV_CONFIG_PATH: '/dev/null', ...options },
    });
    let output = '';
    for (const stream of [child.stdout, child.stderr]) stream.on('data', bytes => {
        output += bytes;
        if (output.length > 1048576) child.kill('SIGKILL');
    });
    const timeout = setTimeout(() => child.kill('SIGKILL'), 15000);
    const done = once(child, 'close').then(([code, signal]) => ({ code, signal, output })).finally(() => clearTimeout(timeout));
    return { child, done };
}
async function check(name, body) {
    if (selected.size && !selected.has(name)) return;
    const database = `hexmem_migration_${randomUUID().replaceAll('-', '')}`;
    assert.match(database, /^hexmem_migration_[a-f0-9]{32}$/);
    const url = `postgres://hexmem@127.0.0.1:5432/${database}`;
    const directory = `/audit/${name}`;
    await admin.query(`CREATE DATABASE ${database}`);
    const pool = new Pool({ connectionString: url, max: 2 });
    const processes = [];
    const context = {
        pool, url, directory,
        run: (root, options) => { const p = migrate(root, url, options); processes.push(p); return p; },
    };
    try {
        await artifact(directory);
        await body(context);
        cases.push({ name, status: 'passed' });
    } catch (error) {
        cases.push({ name, status: 'failed', error: error.message });
        process.exitCode = 1;
    } finally {
        for (const p of processes) if (p.child.exitCode === null && p.child.signalCode === null) p.child.kill('SIGKILL');
        const settled = await Promise.allSettled(processes.map(p => p.done));
        const results = settled.map(result => result.status === 'fulfilled' ? result.value : { code: 1, processError: 'Child process could not complete' });
        try { await writeFile(join(directory, 'process-receipts.json'), JSON.stringify(results, null, 2)); }
        finally {
            try { await pool.end(); }
            finally { await admin.query(`DROP DATABASE ${database} WITH (FORCE)`); }
        }
    }
}

try {
    await check('first-run', async ({ pool, directory, run }) => {
        const first = await run(directory).done;
        assert.equal(first.code, 0);
        const rows = (await pool.query('SELECT name, checksum, legacy_adopted FROM _migrations ORDER BY name')).rows;
        assert.equal(rows.length, 11);
        for (const row of rows) {
            const bytes = await readFile(join(directory, 'dist/migrations', row.name));
            assert.equal(row.checksum, createHash('sha256').update(bytes).digest('hex'));
            assert.equal(row.legacy_adopted, false);
        }
        const before = (await pool.query('SELECT * FROM _migrations ORDER BY name')).rows;
        assert.equal((await run(directory).done).code, 0);
        assert.deepEqual((await pool.query('SELECT * FROM _migrations ORDER BY name')).rows, before);
    });

    await check('checksum-drift', async ({ pool, directory, run }) => {
        const file = join(directory, 'dist/migrations/012_drift_fixture.sql');
        await writeFile(file, 'CREATE TABLE migration_drift_fixture(id integer);\n');
        assert.equal((await run(directory).done).code, 0);
        const before = (await pool.query('SELECT * FROM _migrations ORDER BY name')).rows;
        await appendFile(file, '-- Exact-byte drift, even though meaning is unchanged.\n');
        await writeFile(join(directory, 'dist/migrations/013_must_not_run.sql'), 'CREATE TABLE must_not_run(id integer);');
        const rejected = await run(directory).done;
        assert.equal(rejected.code, 1, 'Changed applied SQL must fail before applying new files');
        assert.equal((await pool.query("SELECT to_regclass('must_not_run') AS name")).rows[0].name, null);
        assert.deepEqual((await pool.query('SELECT * FROM _migrations ORDER BY name')).rows, before);
    });

    await check('failed-sql', async ({ pool, directory, run }) => {
        const sentinel = `NEVER_LOG_MIGRATION_SOURCE_${randomUUID()}`;
        await writeFile(join(directory, 'dist/migrations/012_successful_prefix.sql'), 'CREATE TABLE successful_prefix(id integer);');
        await writeFile(join(directory, 'dist/migrations/013_failed_sql.sql'), `CREATE TABLE failed_candidate(id integer);
            DO $$ BEGIN RAISE EXCEPTION '${sentinel}'; END $$;`);
        const failed = await run(directory).done;
        assert.equal(failed.code, 1);
        assert.ok(!failed.output.includes(sentinel), 'Raw SQL/provider detail leaked from failure');
        assert.equal((await pool.query("SELECT to_regclass('failed_candidate') AS name")).rows[0].name, null);
        assert.equal((await pool.query("SELECT COUNT(*)::int AS n FROM _migrations WHERE name = '013_failed_sql.sql'")).rows[0].n, 0);
        assert.equal((await pool.query("SELECT COUNT(*)::int AS n FROM _migrations WHERE name = '012_successful_prefix.sql'")).rows[0].n, 1);
        await writeFile(join(directory, 'dist/migrations/013_failed_sql.sql'), 'CREATE TABLE fixed_candidate(id integer);');
        assert.equal((await run(directory).done).code, 0);
        assert.equal((await pool.query('SELECT COUNT(*)::int AS n FROM _migrations')).rows[0].n, 13);
    });

    await check('failed-ledger', async ({ pool, directory, run }) => {
        assert.equal((await run(directory).done).code, 0);
        await pool.query('CREATE TABLE mutation_control(n integer); INSERT INTO mutation_control VALUES (0)');
        await pool.query(`CREATE FUNCTION reject_ledger() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN IF NEW.name = '012_ledger_failure.sql' THEN RAISE EXCEPTION 'private ledger failure fixture'; END IF; RETURN NEW; END $$`);
        await pool.query('CREATE TRIGGER reject_ledger BEFORE INSERT ON _migrations FOR EACH ROW EXECUTE FUNCTION reject_ledger()');
        await writeFile(join(directory, 'dist/migrations/012_ledger_failure.sql'), 'CREATE TABLE ledger_candidate(id integer); UPDATE mutation_control SET n = 9;');
        const failed = await run(directory).done;
        assert.equal(failed.code, 1);
        assert.ok(!failed.output.includes('private ledger failure fixture'));
        assert.equal((await pool.query("SELECT to_regclass('ledger_candidate') AS name")).rows[0].name, null, 'SQL committed before its ledger entry');
        assert.equal((await pool.query('SELECT n FROM mutation_control')).rows[0].n, 0, 'Data escaped migration rollback');
        assert.equal((await pool.query('SELECT COUNT(*)::int AS n FROM _migrations')).rows[0].n, 11);
        await pool.query('DROP TRIGGER reject_ledger ON _migrations');
        assert.equal((await run(directory).done).code, 0);
        assert.equal((await pool.query('SELECT n FROM mutation_control')).rows[0].n, 9);
    });

    await check('concurrent-runners', async ({ pool, directory, run }) => {
        await writeFile(join(directory, 'dist/migrations/012_once.sql'), `SELECT pg_sleep(0.3); CREATE TABLE concurrent_once(n integer); INSERT INTO concurrent_once VALUES (1);`);
        const hold = await pool.connect();
        try {
            await hold.query('SELECT pg_advisory_lock(684257, 4)');
            const a = run(directory); const b = run(directory);
            let waiting = 0;
            for (let i = 0; i < 150; i++) {
                waiting = (await hold.query(`SELECT COUNT(*)::int AS n FROM pg_stat_activity
                    WHERE datname = current_database() AND wait_event_type = 'Lock'
                    AND query = 'SELECT pg_advisory_lock($1, $2)'`)).rows[0].n;
                if (waiting === 2) break;
                await new Promise(resolve => setTimeout(resolve, 20));
            }
            await hold.query('SELECT pg_advisory_unlock(684257, 4)');
            const results = await Promise.all([a.done, b.done]);
            assert.equal(waiting, 2, 'Both actual processes must overlap at the migration lock');
            assert.deepEqual(results.map(result => result.code), [0, 0]);
            assert.equal(results.filter(result => result.output.includes('Applied 12 migration(s)')).length, 1);
            assert.equal(results.filter(result => result.output.includes('All migrations up to date')).length, 1);
            assert.equal((await pool.query('SELECT COUNT(*)::int AS n FROM _migrations')).rows[0].n, 12);
            assert.equal((await pool.query('SELECT COUNT(*)::int AS n FROM concurrent_once')).rows[0].n, 1);
        } finally { await hold.query('SELECT pg_advisory_unlock_all()'); hold.release(); }
    });

    await check('lock-timeout', async ({ pool, directory, run }) => {
        const hold = await pool.connect();
        try {
            await hold.query('SELECT pg_advisory_lock(684257, 4)');
            const result = await run(directory, { HEXMEM_MIGRATION_LOCK_TIMEOUT_MS: '100' }).done;
            assert.equal(result.code, 1);
            assert.ok(result.output.includes('MIGRATION_LOCK_TIMEOUT'));
            assert.equal((await pool.query("SELECT to_regclass('_migrations') AS name")).rows[0].name, null);
        } finally { await hold.query('SELECT pg_advisory_unlock_all()'); hold.release(); }
        assert.equal((await run(directory).done).code, 0);
        assert.equal((await pool.query(`SELECT COUNT(*)::int AS n FROM pg_locks
            WHERE locktype = 'advisory' AND database = (SELECT oid FROM pg_database WHERE datname = current_database())
            AND classid = 684257 AND objid = 4`)).rows[0].n, 0);
    });

    await check('legacy-adoption', async ({ pool, directory, run }) => {
        assert.equal((await run(directory).done).code, 0);
        await pool.query('ALTER TABLE _migrations DROP COLUMN checksum; ALTER TABLE _migrations DROP COLUMN legacy_adopted');
        const before = (await pool.query('SELECT id, name, applied_at FROM _migrations ORDER BY id')).rows;
        assert.equal((await run(directory).done).code, 0);
        const after = (await pool.query('SELECT id, name, applied_at FROM _migrations ORDER BY id')).rows;
        assert.deepEqual(after, before, 'Legacy execution receipts were rewritten');
        const adopted = (await pool.query('SELECT name, checksum, legacy_adopted FROM _migrations ORDER BY id')).rows;
        assert.equal(adopted.length, 11);
        for (const row of adopted) {
            assert.equal(row.checksum, createHash('sha256').update(await readFile(join(directory, 'dist/migrations', row.name))).digest('hex'));
            assert.equal(row.legacy_adopted, true);
        }
        await writeFile(join(directory, 'dist/migrations/012_after_legacy.sql'), 'CREATE TABLE after_legacy(n integer);');
        assert.equal((await run(directory).done).code, 0);
        assert.equal((await pool.query("SELECT legacy_adopted FROM _migrations WHERE name = '012_after_legacy.sql'")).rows[0].legacy_adopted, false);
    });

    await check('unknown-legacy-refused', async ({ pool, directory, run }) => {
        assert.equal((await run(directory).done).code, 0);
        await pool.query('ALTER TABLE _migrations DROP COLUMN checksum; ALTER TABLE _migrations DROP COLUMN legacy_adopted');
        await pool.query("INSERT INTO _migrations(name) VALUES ('012_unverified.sql')");
        await writeFile(join(directory, 'dist/migrations/012_unverified.sql'), 'CREATE TABLE unverified(n integer);');
        const before = (await pool.query('SELECT * FROM _migrations ORDER BY id')).rows;
        const refused = await run(directory).done;
        assert.equal(refused.code, 1);
        assert.ok(refused.output.includes('MIGRATION_LEGACY'));
        assert.deepEqual((await pool.query('SELECT * FROM _migrations ORDER BY id')).rows, before);
        assert.equal((await pool.query("SELECT to_regclass('unverified') AS name")).rows[0].name, null);
        assert.equal((await pool.query("SELECT COUNT(*)::int AS n FROM information_schema.columns WHERE table_name = '_migrations' AND column_name = 'checksum'")).rows[0].n, 0);
    });

    await check('legacy-pinned-drift', async ({ pool, directory, run }) => {
        assert.equal((await run(directory).done).code, 0);
        await pool.query('ALTER TABLE _migrations DROP COLUMN checksum; ALTER TABLE _migrations DROP COLUMN legacy_adopted');
        const before = (await pool.query('SELECT * FROM _migrations ORDER BY id')).rows;
        await appendFile(join(directory, 'dist/migrations/002_agents.sql'), '\n-- Unverified historical change\n');
        const refused = await run(directory).done;
        assert.equal(refused.code, 1);
        assert.ok(refused.output.includes('MIGRATION_DRIFT'));
        assert.deepEqual((await pool.query('SELECT * FROM _migrations ORDER BY id')).rows, before);
        assert.equal((await pool.query("SELECT COUNT(*)::int AS n FROM information_schema.columns WHERE table_name = '_migrations' AND column_name = 'checksum'")).rows[0].n, 0);
    });

    await check('interrupted-run-recovery', async ({ pool, directory, run }) => {
        assert.equal((await run(directory).done).code, 0);
        await writeFile(join(directory, 'dist/migrations/012_interrupt.sql'), 'SELECT pg_sleep(2); CREATE TABLE interrupted_once(n integer); INSERT INTO interrupted_once VALUES (1);');
        const interrupted = run(directory);
        let active = false;
        for (let i = 0; i < 150; i++) {
            active = (await pool.query(`SELECT EXISTS(SELECT 1 FROM pg_stat_activity
                WHERE datname = current_database() AND wait_event_type = 'Timeout'
                AND query LIKE 'SELECT pg_sleep(2); CREATE TABLE interrupted_once%') AS active`)).rows[0].active;
            if (active) break;
            await new Promise(resolve => setTimeout(resolve, 20));
        }
        assert.equal(active, true, 'Actual migration never reached its controlled execution boundary');
        interrupted.child.kill('SIGTERM');
        const result = await interrupted.done;
        assert.equal(result.signal, 'SIGTERM');
        // The next real runner waits for the old backend/session to unwind.
        const recovered = await run(directory, { HEXMEM_MIGRATION_LOCK_TIMEOUT_MS: '6000' }).done;
        assert.equal(recovered.code, 0);
        assert.equal((await pool.query('SELECT COUNT(*)::int AS n FROM _migrations')).rows[0].n, 12);
        assert.equal((await pool.query('SELECT COUNT(*)::int AS n FROM interrupted_once')).rows[0].n, 1);
        assert.equal((await pool.query(`SELECT COUNT(*)::int AS n FROM pg_locks
            WHERE locktype = 'advisory' AND database = (SELECT oid FROM pg_database WHERE datname = current_database())
            AND classid = 684257 AND objid = 4`)).rows[0].n, 0);
    });

    await check('missing-history-file', async ({ pool, directory, run }) => {
        assert.equal((await run(directory).done).code, 0);
        const before = (await pool.query('SELECT * FROM _migrations ORDER BY id')).rows;
        await unlink(join(directory, 'dist/migrations/011_query_log.sql'));
        await writeFile(join(directory, 'dist/migrations/012_new.sql'), 'CREATE TABLE new_after_missing(n integer);');
        assert.equal((await run(directory).done).code, 1);
        assert.deepEqual((await pool.query('SELECT * FROM _migrations ORDER BY id')).rows, before);
        assert.equal((await pool.query("SELECT to_regclass('new_after_missing') AS name")).rows[0].name, null);
    });

    await check('retroactive-insertion', async ({ pool, directory, run }) => {
        await writeFile(join(directory, 'dist/migrations/020_later.sql'), 'CREATE TABLE later(n integer);');
        assert.equal((await run(directory).done).code, 0);
        const before = (await pool.query('SELECT * FROM _migrations ORDER BY id')).rows;
        await writeFile(join(directory, 'dist/migrations/012_inserted.sql'), 'CREATE TABLE inserted_retroactively(n integer);');
        assert.equal((await run(directory).done).code, 1);
        assert.deepEqual((await pool.query('SELECT * FROM _migrations ORDER BY id')).rows, before);
        assert.equal((await pool.query("SELECT to_regclass('inserted_retroactively') AS name")).rows[0].name, null);
    });

    await check('incomplete-release-assets', async ({ pool, directory, run }) => {
        await unlink(join(directory, 'dist/migrations/001_extensions.sql'));
        const result = await run(directory).done;
        assert.equal(result.code, 1);
        assert.equal((await pool.query("SELECT to_regclass('_migrations') AS name")).rows[0].name, null, 'Incomplete release mutated the database before asset validation');
    });

    await check('legacy-pending-prefix', async ({ pool, directory, run }) => {
        const names = ['001_extensions.sql', '002_agents.sql', '003_sessions.sql'];
        for (const name of names) {
            await pool.query(await readFile(join(directory, 'dist/migrations', name), 'utf8'));
            await pool.query('INSERT INTO _migrations(name) VALUES ($1)', [name]);
        }
        const before = (await pool.query('SELECT id, name, applied_at FROM _migrations ORDER BY id')).rows;
        assert.equal((await run(directory).done).code, 0);
        assert.deepEqual((await pool.query('SELECT id, name, applied_at FROM _migrations ORDER BY id LIMIT 3')).rows, before);
        const rows = (await pool.query('SELECT name, legacy_adopted FROM _migrations ORDER BY id')).rows;
        assert.equal(rows.length, 11);
        assert.ok(rows.slice(0, 3).every(row => row.legacy_adopted));
        assert.ok(rows.slice(3).every(row => !row.legacy_adopted));
        assert.ok((await pool.query("SELECT to_regclass('query_log') AS name")).rows[0].name);
    });

    await check('client-affinity', async ({ pool, directory, run }) => {
        assert.equal((await run(directory).done).code, 0);
        await pool.query(`CREATE FUNCTION check_affinity() RETURNS trigger LANGUAGE plpgsql AS $$
            DECLARE owner record;
            BEGIN IF NEW.name = '012_affinity.sql' THEN
                SELECT pid, transaction_id INTO owner FROM migration_affinity;
                IF owner.pid <> pg_backend_pid() OR owner.transaction_id <> txid_current() THEN
                    RAISE EXCEPTION 'migration used different connection or transaction';
                END IF;
            END IF; RETURN NEW; END $$`);
        await pool.query('CREATE TRIGGER check_affinity BEFORE INSERT ON _migrations FOR EACH ROW EXECUTE FUNCTION check_affinity()');
        await writeFile(join(directory, 'dist/migrations/012_affinity.sql'), `CREATE TABLE migration_affinity(pid integer, transaction_id bigint);
            INSERT INTO migration_affinity VALUES (pg_backend_pid(), txid_current());`);
        assert.equal((await run(directory).done).code, 0);
        assert.equal((await pool.query("SELECT COUNT(*)::int AS n FROM _migrations WHERE name = '012_affinity.sql'")).rows[0].n, 1);
        assert.equal((await pool.query('SELECT COUNT(*)::int AS n FROM migration_affinity')).rows[0].n, 1);
    });

    await check('asset-validation', async ({ pool, directory, run }) => {
        await writeFile(join(directory, 'dist/migrations/012_one.sql'), 'SELECT 1;');
        await writeFile(join(directory, 'dist/migrations/012_two.sql'), 'SELECT 1;');
        assert.equal((await run(directory).done).code, 1);
        assert.equal((await pool.query("SELECT to_regclass('_migrations') AS name")).rows[0].name, null);
        await unlink(join(directory, 'dist/migrations/012_two.sql'));
        await writeFile(join(directory, 'dist/migrations/012_one.sql'), Buffer.from([0xff]));
        assert.equal((await run(directory).done).code, 1);
        await unlink(join(directory, 'dist/migrations/012_one.sql'));
        for (const name of await readdir(join(directory, 'dist/migrations'))) await unlink(join(directory, 'dist/migrations', name));
        assert.equal((await run(directory).done).code, 1);
        assert.equal((await pool.query("SELECT to_regclass('_migrations') AS name")).rows[0].name, null);
    });

    await check('transaction-controls', async ({ pool, directory, run }) => {
        const filename = join(directory, 'dist/migrations/012_control.sql');
        for (const command of ['COMMIT;', '-- CR-only SQL comment\rCOMMIT;', 'BEGIN;', 'START TRANSACTION;', 'ROLLBACK;', 'END;', 'SAVEPOINT injection;', 'PREPARE TRANSACTION \'injection\';']) {
            await writeFile(filename, `CREATE TABLE transaction_escape(n integer); ${command}`);
            const result = await run(directory).done;
            assert.equal(result.code, 1, `Transaction escape was accepted: ${command}`);
            assert.ok(result.output.includes('MIGRATION_SQL'));
            assert.equal((await pool.query("SELECT to_regclass('_migrations') AS name")).rows[0].name, null);
            assert.equal((await pool.query("SELECT to_regclass('transaction_escape') AS name")).rows[0].name, null);
        }
        await writeFile(filename, `-- COMMIT; is only a comment
            /* BEGIN; /* nested ROLLBACK; */ END; */
            CREATE TABLE transaction_text(value text);
            INSERT INTO transaction_text VALUES ('COMMIT; BEGIN;');
            DO $fixture$ BEGIN PERFORM 'ROLLBACK;'; END $fixture$;`);
        assert.equal((await run(directory).done).code, 0);
        assert.equal((await pool.query('SELECT value FROM transaction_text')).rows[0].value, 'COMMIT; BEGIN;');
        await writeFile(join(directory, 'dist/migrations/013_string_setting.sql'), 'SET standard_conforming_strings = off;');
        await writeFile(join(directory, 'dist/migrations/014_literal_escape.sql'), "CREATE TABLE escaped_control(value text); INSERT INTO escaped_control VALUES ('abc\\'def'); COMMIT; --'");
        assert.equal((await run(directory).done).code, 1);
        assert.equal((await pool.query("SELECT to_regclass('escaped_control') AS name")).rows[0].name, null);
        assert.equal((await pool.query("SELECT COUNT(*)::int AS n FROM _migrations WHERE name = '014_literal_escape.sql'")).rows[0].n, 0);
    });

    await check('dollar-identifier-controls', async ({ pool, directory, run }) => {
        const filename = join(directory, 'dist/migrations/012_identifier_escape.sql');
        // PostgreSQL permits dollars inside unquoted identifiers; they must not
        // open quoted bodies that hide a genuine top-level transaction command.
        for (const identifier of ['a$tag$', 'a$$', 'føø$tag$', '字$标签$']) {
            await writeFile(filename, `CREATE TABLE tx_escape (${identifier} integer);
                COMMIT;
                SELECT ${identifier} FROM tx_escape;`);
            const result = await run(directory).done;
            assert.equal(result.code, 1, `Identifier hid transaction control: ${identifier}`);
            assert.ok(result.output.includes('MIGRATION_SQL'));
            assert.equal((await pool.query("SELECT to_regclass('_migrations') AS name")).rows[0].name, null);
            assert.equal((await pool.query("SELECT to_regclass('tx_escape') AS name")).rows[0].name, null);
        }
        await writeFile(filename, `CREATE TABLE identifier_control(a$tag$ integer, b$$ integer, é$é$ integer);
            INSERT INTO identifier_control VALUES (1, 2, 3);
            DO $genuine$ BEGIN PERFORM 'COMMIT;'; END $genuine$;
            DO $δοκιμή$ BEGIN PERFORM 'ROLLBACK;'; END $δοκιμή$;`);
        assert.equal((await run(directory).done).code, 0, 'Valid dollar identifiers and actual quoted bodies must still migrate');
        assert.deepEqual((await pool.query('SELECT a$tag$, b$$, é$é$ FROM identifier_control')).rows,
            [{ 'a$tag$': 1, 'b$$': 2, 'é$é$': 3 }]);
    });

    await check('continued-escape-controls', async ({ pool, directory, run }) => {
        const filename = join(directory, 'dist/migrations/012_continued_escape.sql');
        // PostgreSQL keeps the originating E-string escape rules across newline
        // continuation fragments even though subsequent quotes have no E prefix.
        const fragments = [
            "E'a'\n'\\''",
            "E'a'\r'\\''",
            "E'a' -- continuation comment\n'\\''",
        ];
        for (const literal of fragments) {
            await writeFile(filename, `CREATE TABLE continued_escape_candidate(value text);
                INSERT INTO continued_escape_candidate VALUES (${literal});
                COMMIT;
                SELECT ${literal};`);
            const result = await run(directory).done;
            assert.equal(result.code, 1, 'Newline-concatenated escape string hid a top-level COMMIT');
            assert.ok(result.output.includes('MIGRATION_SQL'));
            assert.equal((await pool.query("SELECT to_regclass('_migrations') AS name")).rows[0].name, null);
            assert.equal((await pool.query("SELECT to_regclass('continued_escape_candidate') AS name")).rows[0].name, null);
        }
        await writeFile(filename, `CREATE TABLE continued_escape_control(value text);
            INSERT INTO continued_escape_control VALUES (E'a'
            '\\'');
            INSERT INTO continued_escape_control VALUES (E'COMMIT;' -- only literal content
            '\\'');
            INSERT INTO continued_escape_control VALUES ('ordinary'
            ' literal');`);
        assert.equal((await run(directory).done).code, 0, 'Valid continued literals must still execute');
        assert.deepEqual((await pool.query('SELECT value FROM continued_escape_control ORDER BY value COLLATE "C"')).rows,
            [{ value: "COMMIT;'" }, { value: "a'" }, { value: 'ordinary literal' }]);
    });

    await check('restricted-runtime', async ({ pool, url, directory, run }) => {
        assert.equal((await run(directory).done).code, 0);
        const role = `hexmem_runtime_${randomUUID().replaceAll('-', '')}`;
        assert.match(role, /^hexmem_runtime_[a-f0-9]{32}$/);
        await admin.query(`CREATE ROLE ${role} LOGIN NOINHERIT NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS`);
        runtimeRoles.push(role);
        await pool.query(`GRANT USAGE ON SCHEMA public TO ${role}`);
        await pool.query(`GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO ${role}`);
        await pool.query(`REVOKE INSERT, UPDATE, DELETE ON _migrations FROM ${role}`);
        await pool.query(`GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO ${role}`);
        const runtimeUrl = url.replace('postgres://hexmem@', `postgres://${role}@`);
        const restricted = new Pool({ connectionString: runtimeUrl, max: 1 });
        await assert.rejects(restricted.query('CREATE TABLE forbidden_runtime_ddl(n integer)'), error => error.code === '42501');
        const before = (await pool.query('SELECT * FROM _migrations ORDER BY id')).rows;
        const credential = `fixture-${randomUUID()}`;
        await pool.query(`INSERT INTO api_keys(key_hash, key_prefix, name, agent_id, permissions, rate_limit)
            VALUES($1, 'fixture', 'runtime fixture', NULL, '{admin}', 1000)`,
        [createHash('sha256').update(credential).digest('hex')]);
        async function serverAttempt(expectedReady) {
            const child = spawn(process.execPath, [join(directory, 'dist/src/server.js')], {
                cwd: directory, env: { ...process.env, DATABASE_URL: runtimeUrl, DOTENV_CONFIG_PATH: '/dev/null', NODE_ENV: 'production',
                    HEXMEM_AUTO_MIGRATE: undefined, PORT: '3421', GEMINI_API_KEY: '', OPENAI_API_KEY: '' },
                stdio: ['ignore', 'pipe', 'pipe'],
            });
            activeServers.add(child);
            let output = '';
            for (const stream of [child.stdout, child.stderr]) stream.on('data', data => { output += data; if (output.length > 1048576) child.kill('SIGKILL'); });
            const done = once(child, 'close');
            const killed = setTimeout(() => child.kill('SIGKILL'), 10000);
            try {
                let ready = false;
                for (let i = 0; i < 100 && child.exitCode === null; i++) {
                    try { ready = (await fetch('http://127.0.0.1:3421/health', { signal: AbortSignal.timeout(500) })).status === 200; } catch {}
                    if (ready) break;
                    await new Promise(resolve => setTimeout(resolve, 20));
                }
                assert.equal(ready, expectedReady, 'Restricted runtime readiness contradicts migration state');
                if (ready) {
                    const response = await fetch('http://127.0.0.1:3421/api/v1/agents', {
                        method: 'POST', headers: { Authorization: `Bearer ${credential}`, 'Content-Type': 'application/json' },
                        body: JSON.stringify({ slug: `runtime-${randomUUID()}`, display_name: 'DML-only runtime fixture' }),
                    });
                    assert.equal(response.status, 201);
                    assert.ok((await response.json()).id);
                    child.kill('SIGTERM');
                }
                const [code, signal] = await done;
                assert.equal(code, ready ? 0 : 1);
                assert.equal(signal, null);
                assert.ok(!output.includes(credential));
                if (ready) assert.ok(output.includes('Applied migration checksums verified (read-only)'));
            } finally {
                if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
                try { await done; }
                finally { clearTimeout(killed); activeServers.delete(child); }
            }
        }
        try {
            await serverAttempt(true);
            assert.deepEqual((await pool.query('SELECT * FROM _migrations ORDER BY id')).rows, before);
            await writeFile(join(directory, 'dist/migrations/012_pending_runtime.sql'), 'CREATE TABLE pending_runtime(n integer);');
            await serverAttempt(false);
            assert.equal((await pool.query("SELECT to_regclass('pending_runtime') AS name")).rows[0].name, null);
            assert.deepEqual((await pool.query('SELECT * FROM _migrations ORDER BY id')).rows, before);
        } finally { await restricted.end(); }
    });

    await check('invalid-lock-config', async ({ pool, directory, run }) => {
        for (const value of ['0', '-1', '1.5', '100ms', '2147483648']) {
            const result = await run(directory, { HEXMEM_MIGRATION_LOCK_TIMEOUT_MS: value }).done;
            assert.equal(result.code, 1);
            assert.ok(result.output.includes('MIGRATION_CONFIG'));
        }
        assert.equal((await pool.query("SELECT to_regclass('_migrations') AS name")).rows[0].name, null);
    });
} finally {
    let cleanup = 'failed';
    try {
        for (const child of activeServers) if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
        const leftovers = (await admin.query("SELECT datname FROM pg_database WHERE datname LIKE 'hexmem_migration_%'")).rows;
        assert.deepEqual(leftovers, [], 'Disposable migration databases remain');
        for (const role of runtimeRoles) {
            assert.match(role, /^hexmem_runtime_[a-f0-9]{32}$/);
            await admin.query(`DROP ROLE ${role}`);
        }
        const roles = (await admin.query("SELECT rolname FROM pg_roles WHERE rolname LIKE 'hexmem_runtime_%'")).rows;
        assert.deepEqual(roles, [], 'Disposable runtime roles remain');
        if (selected.size) assert.deepEqual(new Set(cases.map(item => item.name)), selected, 'An unknown migration case selector was silently omitted');
        cleanup = 'passed';
    } finally {
        try { await admin.end(); }
        finally { await writeFile('/audit/migration-results.json', JSON.stringify({ node: process.version, cases, disposableDatabaseCleanup: cleanup }, null, 2)); }
    }
    console.log(JSON.stringify({ cases, disposableDatabaseCleanup: cleanup }));
}
