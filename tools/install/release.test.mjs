import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, mkdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fixture } from './fixtures.mjs';
import { buildCatalog, verifyCatalog, sourceFromGit, kitFiles, requireCatalog } from './release.mjs';

test('catalog requires final assets', () => {
  const { candidate, assets, seal, verified } = fixture(['linux-x64', 'macos-arm64', 'windows-x64']);
  const manifest = verified(); assert.equal(manifest.targets.length, 3);
  assert.throws(() => requireCatalog({ ...manifest }));
  assert.throws(() => { manifest.targets[0].name = 'replacement'; });
  assert.throws(() => buildCatalog(candidate, [...assets, assets[0]]), /duplicate/);
  assert.throws(() => buildCatalog(candidate, []), /qualified/);
  for (const mutate of [
    a => { a.bytes[5] = 9; }, a => { a.proof.sha256 = 'e'.repeat(64); },
    a => { a.proof.version = '3.0.0'; }, a => { a.proof.commit = '2'.repeat(40); },
    a => { delete a.proof.kit[kitFiles.at(-1)]; }, a => { a.proof.checks.native = 'true'; },
    a => { a.proof.target = 'linux-arm64'; }, a => { a.proof.clients = {}; },
    a => { a.proof.minSystem = '$(bad)'; },
  ]) {
    const changed = { bytes: Buffer.from(assets[0].bytes), proof: structuredClone(assets[0].proof) };
    mutate(changed); assert.throws(() => buildCatalog(candidate, [changed]));
  }
  const valid = seal(buildCatalog(candidate, assets));
  assert.throws(() => verifyCatalog({ ...valid, fingerprint: '0'.repeat(64) }), /fingerprint/);
  assert.throws(() => verifyCatalog({ ...valid, signature: Buffer.alloc(64) }), /signature/);
  assert.throws(() => verifyCatalog({ ...valid, raw: Buffer.concat([valid.raw, Buffer.from(' ')]) }), /signature/);
  assert.throws(() => verifyCatalog(seal({ ...manifest, version: '2.0.0;false' })));
  for (const [i, field] of [[1, 'notarized'], [2, 'signatures'], [2, 'powershell51']]) {
    const altered = { bytes: assets[i].bytes, proof: structuredClone(assets[i].proof) };
    altered.proof.checks[field] = false;
    assert.throws(() => buildCatalog(candidate, [altered]));
  }
});

test('source kit is read from the exact commit, including hidden references', t => {
  const repo = mkdtempSync(join(tmpdir(), 'hexmem-source-'));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const git = (...args) => execFileSync('git', ['-c','user.name=Fixture','-c','user.email=fixture@localhost',
    '-c','commit.gpgSign=false','-c','core.hooksPath=disabled', ...args], { cwd: repo }).toString().trim();
  git('init','-q');
  function put(path, text) { mkdirSync(dirname(join(repo, path)), { recursive: true }); writeFileSync(join(repo, path), text); }
  put('rust/Cargo.toml', '[package]\nname = "hexmem"\nversion = "3.1.0"\n');
  put('rust/Cargo.lock', 'version = 4'); put('LICENSE','AGPL-3.0-only');
  for (const f of kitFiles.slice(1)) put(`rust/agents/project/${f}`, f);
  git('add','.'); git('commit','-qm','missing first file');
  const before = git('rev-parse','HEAD');
  put(`rust/agents/project/${kitFiles[0]}`, 'present');
  assert.throws(() => sourceFromGit(repo,before));
  git('add','.');git('commit','-qm','include all files');
  const commit = git('rev-parse','HEAD'); const good = sourceFromGit(repo,commit);
  put('rust/Cargo.toml','not this version');
  assert.deepEqual(sourceFromGit(repo,commit),good);
  assert.equal(good.version,'3.1.0'); assert.equal(good.commit,commit);
});
