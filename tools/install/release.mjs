// Maintainer-only tooling. Never signs, uploads, or executes a release artifact.
import { execFileSync } from 'node:child_process';
import { createHash, createPublicKey, verify } from 'node:crypto';
import { mkdirSync, readFileSync, readdirSync, writeFileSync, lstatSync } from 'node:fs';
import { resolve, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

export const repository = 'https://github.com/doesntdev/hexmem';
export const kitFiles = Object.freeze([
  '.agents/skills/hexmem-recall/SKILL.md',
  '.agents/skills/hexmem-recall/references/lookups.md',
  '.agents/skills/hexmem-remember/SKILL.md',
  '.agents/skills/hexmem-remember/references/changes.md',
  'AGENTS.md',
]);
const verified = new WeakSet();
const sha = /^[a-f0-9]{64}$/;
const versionRE = /^3\.\d+\.\d+(?:-[a-zA-Z0-9][a-zA-Z0-9.-]*)?$/;
const targetRE = /^(linux|macos|windows)-(x64|arm64)$/;
function need(value, message) { if (!value) throw new Error(message); }
function matches(re, value) { return typeof value === 'string' && re.test(value) && !/[\r\n]/.test(value); }
function object(value) { return value !== null && !Array.isArray(value) && typeof value === 'object'; }
export const bytesDigest = data => createHash('sha256').update(data).digest('hex');
export const encode = data => Buffer.from(JSON.stringify(data, null, 2) + '\n');
export function publicKeyId(key) {
  const pub = createPublicKey(key);
  need(pub.asymmetricKeyType === 'ed25519', 'expected an Ed25519 public key');
  return bytesDigest(pub.export({ type: 'spki', format: 'der' }));
}
function kitHash(kit) {
  need(object(kit) && Object.keys(kit).length === kitFiles.length, 'agent kit inventory mismatch');
  return bytesDigest(encode(kitFiles.map(name => {
    need(matches(sha, kit[name]), `missing or invalid kit file: ${name}`);
    return [name, kit[name]];
  })));
}
function descriptor(name, data) {
  need(Buffer.isBuffer(data) && data.length > 0, `empty artifact: ${name}`);
  return { name, bytes: data.length, sha256: bytesDigest(data) };
}
function checkDescriptor(item, name) {
  need(item?.name === name && Number.isSafeInteger(item.bytes) && item.bytes > 0
    && matches(sha, item.sha256), `invalid asset: ${name}`);
}
function binaryName(version, target) {
  return `hexmem-${version}-${target}${target.startsWith('windows-') ? '.exe' : ''}`;
}
function checkHeader(data, target) {
  const [platform, cpu] = target.split('-');
  const arm = cpu === 'arm64';
  need(Buffer.isBuffer(data) && data.length >= 64, 'truncated executable');
  if (platform === 'linux') {
    need(data.readUInt32BE() === 0x7f454c46 && data[4] === 2 && data[5] === 1 &&
      data.readUInt16LE(18) === (arm ? 183 : 62), 'wrong ELF target');
  } else if (platform === 'macos') {
    need(data.readUInt32LE() === 0xfeedfacf && data.readUInt32LE(4) === (arm ? 0x100000c : 0x1000007),
      'expected a thin Mach-O for this target');
  } else {
    const pe = data.readUInt32LE(60);
    need(data.readUInt16BE() === 0x4d5a && pe >= 64 && pe <= data.length - 6 &&
      data.readUInt32BE(pe) === 0x50450000 && data.readUInt16LE(pe + 4) === (arm ? 0xaa64 : 0x8664),
      'wrong PE target');
  }
}
function checkTarget(t, version) {
  need(matches(targetRE, t.target), 'unsupported target');
  checkDescriptor(t, binaryName(version, t.target));
  const os = t.target.split('-')[0];
  const floor = os === 'windows' ? /^10\.0\.[1-9]\d{4,5}$/ : /^[1-9]\d?\.\d{1,3}$/;
  need(matches(floor, t.minSystem), 'missing or invalid minimum system');
  if (os === 'windows') need(Number(t.minSystem.split('.')[2]) >= 22000, 'Windows 11 required');
  const expected = { linux: /^$/, macos: /^[A-Z0-9]{10}$/, windows: /^[A-F0-9]{64}$/ };
  need(matches(expected[os], t.signer), 'invalid publisher identity');
  need(object(t.clients) && Object.keys(t.clients).length > 0, 'no qualified native clients');
  for (const [name, value] of Object.entries(t.clients)) {
    need(['codex','hermes','claude','opencode'].includes(name) && matches(/^\d[\w.-]{0,60}$/, value),
      'invalid client qualification');
  }
  const checks = ['native','install','twoWindows','repeat','rollback','recall','isolation','disconnect','minimumSystem'];
  if (os !== 'linux') checks.push('signatures');
  if (os === 'macos') checks.push('notarized');
  if (os === 'windows') checks.push('powershell51','powershell7');
  for (const check of checks) need(t.checks?.[check] === true, `not qualified: ${t.target}/${check}`);
}
function validate(c) {
  need(c?.schema === 1 && matches(versionRE,c.version) && matches(/^[a-f0-9]{40}$/,c.commit)
    && matches(sha,c.kitSha256), 'invalid release identity');
  checkDescriptor(c.source, `hexmem-${c.version}-source.tar`);
  checkDescriptor(c.license, 'LICENSE');
  need(Array.isArray(c.targets) && c.targets.length, 'no qualified targets');
  const seen = new Set();
  for (const item of c.targets) {
    checkTarget(item,c.version);
    need(!seen.has(item.target), `duplicate target: ${item.target}`); seen.add(item.target);
  }
  return c;
}

export function buildCatalog(candidate, assets) {
  const { version, commit, kit, source, license } = candidate;
  const kitSha256 = kitHash(kit);
  const targets = assets.map(({ proof, bytes }) => {
    const { target, minSystem, signer, clients, checks } = proof;
    need(matches(targetRE, target), 'unsupported target');
    need(proof.commit === commit && proof.version === version && kitHash(proof.kit) === kitSha256,
      `source or kit mismatch: ${target}`);
    const artifact = descriptor(binaryName(version, target), bytes);
    need(proof.sha256 === artifact.sha256, `changed bytes: ${target}`);
    checkHeader(bytes, target);
    return { target, ...artifact, minSystem, signer, clients, checks };
  }).sort((a,b) => a.target.localeCompare(b.target,'en'));
  return validate({ schema: 1, version, commit, kitSha256,
    source: descriptor(`hexmem-${version}-source.tar`,source), license: descriptor('LICENSE',license), targets });
}
function freeze(value) {
  if (value && typeof value === 'object') { for (const child of Object.values(value)) freeze(child); Object.freeze(value); }
  return value;
}
export function verifyCatalog({ raw, signature, key, fingerprint }) {
  need(matches(sha,fingerprint) && publicKeyId(key) === fingerprint, 'release key fingerprint mismatch');
  need(Buffer.isBuffer(raw) && raw.length <= 1048576 && Buffer.isBuffer(signature) && signature.length === 64
    && verify(null,raw,key,signature), 'invalid release signature');
  const catalog = validate(JSON.parse(raw.toString('utf8')));
  need(encode(catalog).equals(raw), 'noncanonical release bytes');
  verified.add(freeze(catalog)); return catalog;
}
export function requireCatalog(catalog) {
  need(verified.has(catalog), 'expected a verified release catalog'); return catalog;
}
export function releaseBase(catalog) {
  return `${repository}/releases/download/v${requireCatalog(catalog).version}`;
}
function git(repo, args) {
  return execFileSync('git', ['-C', repo, ...args], { maxBuffer: 128*1024*1024, stdio: ['ignore','pipe','pipe'] });
}
export function sourceFromGit(repo, commit) {
  need(matches(/^[0-9a-f]{40}$/,commit), 'provide a full reviewed commit id');
  const head = git(repo,['rev-parse','--verify',`${commit}^{commit}`]).toString().trim();
  need(head === commit, 'commit identity mismatch');
  const blob = name => git(repo,['cat-file','blob',`${commit}:${name}`]);
  const version = /^version\s*=\s*"([^"]+)"\s*$/m.exec(blob('rust/Cargo.toml').toString())?.[1];
  need(matches(versionRE,version), 'expected HexMem v3 source');
  need(blob('rust/Cargo.lock').length, 'missing lockfile');
  const prefix = 'rust/agents/project/';
  const paths = git(repo,['ls-tree','-r','--name-only','-z',commit,'--',prefix]).toString().split('\0').filter(Boolean);
  need(paths.length === kitFiles.length && kitFiles.every(f => paths.includes(prefix+f)), 'incomplete or changed agent kit');
  const kit = Object.fromEntries(kitFiles.map(file => [file,bytesDigest(blob(prefix+file))]));
  const source = git(repo,['archive','--format=tar',`--prefix=hexmem-${version}/`,commit]);
  return { commit, version, kit, source, license: blob('LICENSE') };
}
function regular(path) {
  need(lstatSync(path).isFile(), `not a regular file: ${path}`); return readFileSync(path);
}
function save(out, name, bytes) { writeFileSync(join(out,name), bytes, { flag: 'wx' }); }
export function prepare({ repo, commit, artifacts, out }) {
  const candidate = sourceFromGit(repo,commit);
  const source = descriptor(`hexmem-${candidate.version}-source.tar`,candidate.source);
  let assets, catalog;
  if (artifacts) {
    const inputs = readdirSync(artifacts).filter(n => n.endsWith('.proof.json')).sort();
    assets = inputs.map(name => {
      const target = name.slice(0,-'.proof.json'.length);
      need(matches(targetRE,target),'invalid proof filename');
      const proof = JSON.parse(regular(join(artifacts,name)));
      need(proof.target === target,'proof filename does not identify the target');
      const bytes = regular(join(artifacts,binaryName(candidate.version,target)));
      return { proof,bytes };
    });
    catalog = buildCatalog(candidate,assets);
  }
  mkdirSync(out, { recursive: false, mode: 0o700 });
  save(out, source.name, candidate.source); save(out, 'LICENSE', candidate.license);
  if (!catalog) return { commit, ...source, kitSha256:kitHash(candidate.kit) };
  for (const a of assets) save(out,binaryName(candidate.version,a.proof.target),a.bytes);
  save(out,'release.json',encode(catalog));
  return { commit, catalog:join(out,'release.json'), targets:catalog.targets.map(t=>t.target) };
}
export function readRelease({ repo, dir, key, fingerprint, commit }) {
  const catalog=verifyCatalog({ raw:regular(join(dir,'release.json')), signature:regular(join(dir,'release.json.sig')),
    key:regular(key),fingerprint });
  need(catalog.commit === commit,'unexpected release commit');
  const source=sourceFromGit(repo,commit);
  need(catalog.version === source.version && catalog.kitSha256 === kitHash(source.kit) &&
    catalog.source.sha256 === bytesDigest(source.source) && catalog.license.sha256 === bytesDigest(source.license),
    'release does not match the reviewed source');
  for (const t of [catalog.source,catalog.license,...catalog.targets]) {
    const data=regular(join(dir,t.name));
    need(data.length===t.bytes && bytesDigest(data)===t.sha256, `asset readback mismatch: ${t.name}`);
    if (t.target) checkHeader(data,t.target);
  }
  return catalog;
}
export function options(args) {
  const names=['repo','commit','artifacts','out','dir','key','fingerprint'];
  const {values}=parseArgs({args,options:Object.fromEntries(names.map(k=>[k,{type:'string'}]))});
  return { repo: process.cwd(), ...values };
}
if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  try {
    const [mode,...args]=process.argv.slice(2); const opts=options(args);
    if (mode==='source' || mode==='prepare') {
      need(opts.out && (mode==='source' ? !opts.artifacts : opts.artifacts), 'expected --out plus --artifacts only for prepare');
      console.log(JSON.stringify(prepare(opts)));
    } else if (mode==='verify') {
      const catalog=readRelease(opts);
      console.log(JSON.stringify({verified:true,commit:catalog.commit,targets:catalog.targets.map(t=>t.target)}));
    } else throw new Error('expected source, prepare or verify; see tools/install/RELEASE.md');
  } catch (e) { console.error(`hexmem release: ${e.message}`);process.exitCode=1; }
}
