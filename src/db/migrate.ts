import { readdir, readFile } from 'node:fs/promises';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';
import { getPool, closePool } from './connection.js';
import { isMainModule } from '../runtime.js';
import { LEGACY_MIGRATION_HASHES } from './legacy-migrations.js';
import { hasTransactionControl } from './migration-sql.js';

const MIGRATIONS_DIR = join(dirname(fileURLToPath(import.meta.url)), '..', '..', 'migrations');
const IDENTITY = /^(\d{3,6})_[a-z0-9_]+\.sql$/;
// Stable two-int namespace, scoped by PostgreSQL to the current database.
const LOCK = [684257, 4];

export class MigrationError extends Error {
    constructor(readonly code: string, message: string) { super(message); }
}
interface Migration { name: string; version: number; sql: string; checksum: string }

function lockTimeout(): string {
    const text = process.env.HEXMEM_MIGRATION_LOCK_TIMEOUT_MS ?? '30000';
    if (!/^\d+$/.test(text) || !Number.isSafeInteger(Number(text)) || Number(text) < 1 || Number(text) > 2147483647) {
        throw new MigrationError('MIGRATION_CONFIG', 'Migration lock timeout must be a positive PostgreSQL-compatible millisecond integer.');
    }
    return `${Number(text)}ms`;
}

async function readManifest(): Promise<Migration[]> {
    const names = (await readdir(MIGRATIONS_DIR)).filter(name => name.endsWith('.sql'));
    if (names.length === 0) throw new MigrationError('MIGRATION_ASSETS', 'No migration SQL assets were found.');
    if (Object.keys(LEGACY_MIGRATION_HASHES).some(name => !names.includes(name))) {
        throw new MigrationError('MIGRATION_ASSETS', 'The packaged historical migration baseline is incomplete.');
    }
    const versions = new Set<number>();
    const manifest: Migration[] = [];
    for (const name of names) {
        const match = IDENTITY.exec(name);
        if (!match || Number(match[1]) < 1 || versions.has(Number(match[1]))) {
            throw new MigrationError('MIGRATION_IDENTITY', 'Migration SQL identities must be unique positive numbered filenames.');
        }
        versions.add(Number(match[1]));
        const bytes = await readFile(join(MIGRATIONS_DIR, name));
        const checksum = createHash('sha256').update(bytes).digest('hex');
        let sql: string;
        try {
            sql = new TextDecoder('utf-8', { fatal: true }).decode(bytes);
            if (!sql.trim() || hasTransactionControl(sql)) throw new Error('Unsupported SQL');
        } catch {
            throw new MigrationError('MIGRATION_SQL', `Migration ${name} must contain valid UTF-8 transactional SQL without transaction control.`);
        }
        if (Object.hasOwn(LEGACY_MIGRATION_HASHES, name) && checksum !== LEGACY_MIGRATION_HASHES[name]) {
            throw new MigrationError('MIGRATION_DRIFT', `Released migration ${name} no longer matches its pinned bytes.`);
        }
        manifest.push({ name, version: Number(match[1]), sql, checksum });
    }
    return manifest.sort((a, b) => a.version - b.version);
}

/** One leased client and one session advisory lock own the complete ordered run.
 * Each migration's SQL and ledger row commit together; prior successful files are
 * preserved if a later file fails. No transaction state is returned to the pool.
 */
export async function runMigrations(options: { verifyOnly?: boolean } = {}): Promise<string[]> {
    const timeout = lockTimeout();
    const manifest = await readManifest();
    const client = await getPool().connect();
    let locked = false;
    let inTransaction = false;
    try {
        await client.query("SELECT set_config('lock_timeout', $1, false)", [timeout]);
        try {
            await client.query('SELECT pg_advisory_lock($1, $2)', LOCK);
            locked = true;
        } catch (error) {
            if ((error as { code?: string }).code === '55P03') {
                throw new MigrationError('MIGRATION_LOCK_TIMEOUT', 'Timed out waiting for the database migration lock; no migration was attempted.');
            }
            throw error;
        }
        await client.query(options.verifyOnly ? 'BEGIN READ ONLY' : 'BEGIN');
        inTransaction = true;
        if (options.verifyOnly) {
            const { rows } = await client.query<{ name: string; checksum: string | null }>(
                'SELECT name, checksum FROM public._migrations ORDER BY id',
            );
            if (rows.length !== manifest.length || rows.some((row, index) =>
                row.name !== manifest[index].name || row.checksum !== manifest[index].checksum)) {
                throw new MigrationError('MIGRATION_NOT_READY', 'The database migration ledger is not current; run the operator migration command before starting the service.');
            }
            await client.query('COMMIT');
            inTransaction = false;
            console.log('[migrate] Applied migration checksums verified (read-only)');
            return [];
        }
        await client.query(`CREATE TABLE IF NOT EXISTS public._migrations (
            id SERIAL PRIMARY KEY, name TEXT UNIQUE NOT NULL,
            applied_at TIMESTAMPTZ DEFAULT NOW(),
            checksum TEXT, legacy_adopted BOOLEAN NOT NULL DEFAULT FALSE
        )`);
        await client.query('ALTER TABLE public._migrations ADD COLUMN IF NOT EXISTS checksum TEXT');
        await client.query('ALTER TABLE public._migrations ADD COLUMN IF NOT EXISTS legacy_adopted BOOLEAN NOT NULL DEFAULT FALSE');
        const { rows } = await client.query<{ id: number; name: string; checksum: string | null }>(
            'SELECT id, name, checksum FROM public._migrations ORDER BY id',
        );
        // Ledger IDs record execution order. A history must be an exact prefix,
        // not merely a set: this catches missing files and retroactive insertions.
        for (let index = 0; index < rows.length; index++) {
            const row = rows[index];
            const asset = manifest[index];
            if (!asset || row.name !== asset.name) {
                throw new MigrationError('MIGRATION_HISTORY', 'Applied migration history is not an ordered prefix of the packaged SQL assets.');
            }
            if (row.checksum === null) {
                if (!Object.hasOwn(LEGACY_MIGRATION_HASHES, row.name) || LEGACY_MIGRATION_HASHES[row.name] !== asset.checksum) {
                    throw new MigrationError('MIGRATION_LEGACY', 'Unverified legacy history cannot be adopted; review the original released SQL before proceeding.');
                }
            } else if (row.checksum !== asset.checksum) {
                throw new MigrationError('MIGRATION_DRIFT', `Applied migration ${asset.name} no longer matches its recorded bytes.`);
            }
        }
        for (const row of rows.filter(row => row.checksum === null)) {
            await client.query('UPDATE public._migrations SET checksum = $1, legacy_adopted = TRUE WHERE id = $2',
                [LEGACY_MIGRATION_HASHES[row.name], row.id]);
        }
        await client.query('ALTER TABLE public._migrations ALTER COLUMN checksum SET NOT NULL');
        await client.query('COMMIT');
        inTransaction = false;
        const applied: string[] = [];
        for (const migration of manifest.slice(rows.length)) {
            await client.query('BEGIN');
            inTransaction = true;
            // Match the lexical validator even if a prior trusted script changed
            // the session's string setting; this local value resets at commit.
            await client.query('SET LOCAL standard_conforming_strings = on');
            console.log(`[migrate] Applying: ${migration.name}`);
            await client.query(migration.sql);
            await client.query('INSERT INTO public._migrations (name, checksum, legacy_adopted) VALUES ($1, $2, FALSE)',
                [migration.name, migration.checksum]);
            await client.query('COMMIT');
            inTransaction = false;
            applied.push(migration.name);
            console.log(`[migrate] Applied: ${migration.name}`);
        }
        console.log(applied.length ? `[migrate] Applied ${applied.length} migration(s)` : '[migrate] All migrations up to date');
        return applied;
    } catch (error) {
        if (error instanceof MigrationError) throw error;
        throw new MigrationError('MIGRATION_FAILED', 'Migration command failed or its commit outcome is uncertain. Inspect the ledger before retrying; SQL and database details are not logged.');
    } finally {
        try {
            if (inTransaction) await client.query('ROLLBACK').catch(() => {});
            if (locked) await client.query('SELECT pg_advisory_unlock($1, $2)', LOCK).catch(() => {});
        } finally {
            // Closing the session also releases locks after a lost unlock response.
            client.release(true);
        }
    }
}

if (isMainModule(import.meta.url)) {
    runMigrations().catch(error => {
        console.error(error instanceof MigrationError ? `[${error.code}] ${error.message}` : 'Migration command could not read assets or connect to the database.');
        process.exitCode = 1;
    }).finally(closePool);
}
