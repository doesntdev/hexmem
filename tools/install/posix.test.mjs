import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fixture } from './fixtures.mjs';
import { bytesDigest } from './release.mjs';
import { renderPosix } from './posix.mjs';

test('only verified bytes receive a tty', { skip: process.platform !== 'linux' }, t => {
  const dir = mkdtempSync(join(tmpdir(), 'hexmem home Ω '));
  t.after(() => rmSync(dir, {recursive:true,force:true}));
  const target = `linux-${process.arch}`;
  const f = fixture([target]);
  // Use a real native executable to observe argv and tty delivery. No network.
  f.assets[0].bytes = readFileSync('/bin/sh');
  f.assets[0].proof.sha256 = bytesDigest(f.assets[0].bytes);
  const command = renderPosix(f.verified());
  const put = (name,src) => { writeFileSync(join(dir,name),src);chmodSync(join(dir,name),0o700); };
  put('setup','test -t 0 || exit 19\nread -r answer\ntest "$answer" = yes || exit 20\necho WIZARD-STARTED\nexit "$STATUS"\n');
  put('curl',`#!/bin/sh
set -eu
[ "$1" = -q ] || exit 31
case " $* " in *" --proto =https --proto-redir =https "*) ;; *) exit 32;; esac
while [ "$1" != -o ]; do shift; done
out="$2"
case "$FAIL" in
  http) exit 22 ;;
  short) printf 'short' > "$out" ;;
  altered) cp /bin/sh "$out"; printf 'x' | dd of="$out" bs=1 seek=60 conv=notrunc 2>/dev/null ;;
  *) cp /bin/sh "$out" ;;
esac
if [ "$FAIL" = redirect ]; then printf 302; else printf 200; fi
`);
  function run(fail='',status=0) {
    const p = spawnSync('script',['-qec',command,'/dev/null'],{cwd:dir,env:{HOME:dir,PATH:`${dir}:/usr/bin:/bin`,SHELL:'/bin/sh',FAIL:fail,STATUS:String(status)},input:'yes\n',encoding:'utf8',timeout:15000});
    assert.ifError(p.error);assert.equal(readdirSync(dir).some(n=>n.startsWith('.hexmem-setup.')),false);return p;
  }
  let ok=run();assert.equal(ok.status,0,ok.stdout);assert.match(ok.stdout,/WIZARD-STARTED/);
  assert.equal(run('',130).status,130);
  for(const why of ['http','short','altered','redirect']) { const bad=run(why);assert.notEqual(bad.status,0);assert.doesNotMatch(bad.stdout,/WIZARD-STARTED/); }
  put('getconf','#!/bin/sh\necho glibc 2.17\n');assert.notEqual(run().status,0);
  put('uname','#!/bin/sh\necho unknown\n');assert.notEqual(run().status,0);
  const pipe=spawnSync('sh',['-c',command],{cwd:dir,input:'yes\n',encoding:'utf8'});assert.notEqual(pipe.status,0);
});

test('the shell only offers qualified architectures and uses one line', () => {
  const verified=fixture(['linux-x64','linux-arm64','macos-x64','macos-arm64']).verified();
  const text=renderPosix(verified);
  assert.doesNotMatch(text,/[\r\n]/);assert.ok(Buffer.byteLength(text)<4096);
  for (const t of verified.targets) {assert.ok(text.includes(t.sha256));assert.ok(text.includes(t.name));}
  assert.equal(renderPosix(fixture(['windows-x64']).verified()),null);
  assert.throws(()=>renderPosix({...verified}));
});
