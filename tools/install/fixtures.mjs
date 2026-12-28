// Test-only synthetic headers, never native qualification or publishable builds.
import { generateKeyPairSync, sign } from 'node:crypto';
import { buildCatalog, bytesDigest, verifyCatalog, kitFiles, publicKeyId, encode } from './release.mjs';

export function fixture(targets = ['linux-x64']) {
  const source = Buffer.from('isolated fixture source');
  const license = Buffer.from('fixture license');
  const kit = Object.fromEntries(kitFiles.map(path => [path, bytesDigest(Buffer.from(path))]));
  const candidate = { commit: '1'.repeat(40), version: '3.1.0', kit, source, license };
  const assets = targets.map(target => {
    const [os, cpu] = target.split('-');
    const bytes = Buffer.alloc(256);
    const arm = cpu === 'arm64';
    if (os === 'windows') {
      bytes.write('MZ'); bytes.writeUInt32LE(128, 60); bytes.write('PE\0\0', 128);
      bytes.writeUInt16LE(arm ? 0xaa64 : 0x8664, 132);
    } else if (os === 'macos') {
      bytes.writeUInt32LE(0xfeedfacf); bytes.writeUInt32LE(arm ? 0x100000c : 0x1000007, 4);
    } else {
      bytes.write('\x7fELF'); bytes[4] = 2; bytes[5] = 1; bytes.writeUInt16LE(arm ? 183 : 62, 18);
    }
    const proof = {
      target, commit: candidate.commit, version: candidate.version, kit: { ...kit },
      sha256: bytesDigest(bytes), minSystem: { linux: '2.35', windows: '10.0.22000', macos: '14.0' }[os],
      signer: { linux: '', windows: 'A'.repeat(64), macos: 'ABCDEFGHIJ' }[os],
      clients: { codex: '0.179.0' },
      checks: { native: true, install: true, twoWindows: true, repeat: true, rollback: true,
        recall: true, isolation: true, disconnect: true, signatures: true, notarized: true,
        powershell51: true, powershell7: true, minimumSystem: true },
    };
    return { bytes, proof };
  });
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  const key = publicKey.export({ type: 'spki', format: 'pem' });
  const fingerprint = publicKeyId(key);
  const seal = catalog => {
    const raw = encode(catalog);
    const signature = sign(null, raw, privateKey);
    return { raw, signature, key, fingerprint };
  };
  return { candidate, assets, seal, verified: () => verifyCatalog(seal(buildCatalog(candidate, assets))) };
}
