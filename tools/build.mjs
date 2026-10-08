#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import { rm, cp, readdir, chmod } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { dirname, resolve, join } from 'node:path';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const dist = join(root, 'dist');
// Always compile from a clean output tree; no stale code can enter a release.
await rm(dist, { recursive: true, force: true });
const built = spawnSync(process.execPath, [join(root, 'node_modules/typescript/bin/tsc'), '-p', join(root, 'tsconfig.json')], {
    cwd: root, stdio: 'inherit', timeout: 120000,
});
if (built.error) throw built.error;
if (built.status !== 0) process.exit(built.status ?? 1);
const migrations = join(root, 'migrations');
const names = await readdir(migrations);
if (!names.some(name => /^\d+.*\.sql$/.test(name))) throw new Error('No migration assets found');
await cp(migrations, join(dist, 'migrations'), {
    recursive: true,
    filter: path => path === migrations || /^\d+.*\.sql$/.test(path.slice(migrations.length + 1)),
});
for (const entry of ['cli.js', 'admin.js']) await chmod(join(dist, 'src', entry), 0o755);
