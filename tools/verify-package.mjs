#!/usr/bin/env node
/** Verify the real npm tarball, installed CLI and public SDK; no credentials or DB.
 * The output directory must be dedicated scratch space. Network is used only by npm.
 */
import { spawnSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync, realpathSync, readdirSync } from 'node:fs';
import { dirname, resolve, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const output = resolve(process.argv[2] || join(root, '.verification', `package-${Date.now()}`));
mkdirSync(output, { recursive: true });
function run(command, args, cwd = root) {
    const result = spawnSync(command, args, { cwd, encoding: 'utf8', timeout: 120000, maxBuffer: 8 * 1024 * 1024 });
    if (result.error) throw result.error;
    assert.equal(result.status, 0, `${command} ${args.join(' ')} failed: ${result.stderr || result.stdout}`);
    return result.stdout;
}
run('npm', ['run', 'build']);
const packed = JSON.parse(run('npm', ['pack', '--json', '--pack-destination', output]))[0];
writeFileSync(join(output, 'pack.json'), JSON.stringify(packed, null, 2));
const names = packed.files.map(file => file.path);
const required = ['dist/src/server.js', 'dist/src/cli.js', 'dist/src/admin.js', 'dist/sdk/index.js', 'dist/sdk/index.d.ts'];
for (const name of required) assert.ok(names.includes(name), `npm tarball is missing ${name}`);
const migrations = names.filter(name => /^dist\/migrations\/\d+.*\.sql$/.test(name));
const sourceMigrations = readdirSync(join(root, 'migrations')).filter(name => /^\d+.*\.sql$/.test(name));
assert.ok(sourceMigrations.length > 0, 'Source migrations must be present');
assert.deepEqual(migrations.map(name => name.slice('dist/migrations/'.length)).sort(), sourceMigrations.sort(), 'Every migration must be shipped beside the compiled runner');
assert.ok(!names.some(name => name.startsWith('src/') || name.startsWith('tests/') || name.startsWith('.verification/') || name.startsWith('.env')), 'Tarball contains development/private files');
const consumer = join(output, 'consumer');
mkdirSync(consumer);
writeFileSync(join(consumer, 'package.json'), JSON.stringify({ name: 'hexmem-artifact-consumer', private: true, type: 'module' }));
run('npm', ['install', '--ignore-scripts', '--omit=dev', '--no-audit', '--no-fund', join(output, packed.filename)], consumer);
const sdk = run('node', ['--input-type=module', '-e', `
    import { HexMem } from 'hexmem';
    import { HexMem as Subpath } from 'hexmem/sdk';
    if (HexMem !== Subpath) throw new Error('SDK exports disagree');
    new HexMem({baseUrl:'http://127.0.0.1:1',apiKey:'artifact-nonsecret'});
    console.log('SDK import has no startup side effects');
`], consumer);
assert.ok(sdk.includes('SDK import has no startup side effects'));
const cli = join(consumer, 'node_modules/.bin/hexmem');
const adminCli = join(consumer, 'node_modules/.bin/hexmem-admin');
assert.ok(run(adminCli, ['help'], consumer).includes('hexmem-admin bootstrap'));
const help = run(cli, ['help'], consumer);
assert.ok(help.includes('HexMem Memory CLI'));
const invalid = spawnSync(cli, ['not-a-command'], { cwd: consumer, encoding: 'utf8', timeout: 10000 });
assert.equal(invalid.status, 1, 'Invalid command must fail rather than hang');
const installed = join(consumer, 'node_modules/hexmem');
const manifest = JSON.parse(readFileSync(join(installed, 'package.json'), 'utf8'));
assert.equal(realpathSync(cli), realpathSync(join(installed, manifest.bin.hexmem)));
assert.equal(realpathSync(adminCli), realpathSync(join(installed, manifest.bin['hexmem-admin'])));
writeFileSync(join(consumer, 'typecheck.mts'), `import { HexMem, type Fact } from 'hexmem';\nimport { HexMem as SDK } from 'hexmem/sdk';\nconst client: SDK = new HexMem({baseUrl:'http://localhost:1',apiKey:'nonsecret'});\nconst fact: Promise<Fact> = client.getFact('id');\nvoid fact;\n`);
run(process.execPath, [join(root, 'node_modules/typescript/bin/tsc'), '--noEmit', '--strict', '--skipLibCheck',
    '--module', 'Node16', '--moduleResolution', 'Node16', '--target', 'ES2022', 'typecheck.mts'], consumer);
writeFileSync(join(output, 'receipt.json'), JSON.stringify({
    tarball: join(output, packed.filename), consumer, installed, migrationCount: migrations.length,
    sdkImport: 'passed', sdkDeclarations: 'passed', installedCliHelp: 'passed', installedAdminHelp: 'passed', invalidCommand: 'exit 1',
}, null, 2));
console.log(`Package artifact verified; receipt: ${join(output, 'receipt.json')}`);
