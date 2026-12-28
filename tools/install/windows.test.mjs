import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fixture } from './fixtures.mjs';
import { renderWindows, windowsChecks } from './windows.mjs';

test('reject before process start', () => {
  const c=fixture(['windows-x64','windows-arm64']).verified();
  const command=renderWindows(c);
  assert.throws(()=>renderWindows(structuredClone(c)));
  assert.equal(renderWindows(fixture().verified()),null);
  assert.doesNotMatch(command,/[\r\n]|&&|\|\||Invoke-Expression|ExecutionPolicy|Set-ExecutionPolicy|RunAs/i);
  for(const t of c.targets) {assert.ok(command.includes(t.sha256));assert.ok(command.includes(t.name));assert.ok(command.includes(t.signer));}
  assert.ok(command.indexOf('Get-FileHash')<command.indexOf('& $file setup'));
  assert.ok(command.indexOf('Get-AuthenticodeSignature')<command.indexOf('& $file setup'));
});

for (const shell of ['powershell.exe','pwsh.exe']) {
  test(`${shell} parses the copy command and enforces the native gates`,{skip:process.platform!=='win32'},()=>{
    const c=fixture(['windows-x64','windows-arm64']).verified();
    const {select,checkTransfer,checkSignature}=windowsChecks(c);
    const run=body=>spawnSync(shell,['-NoLogo','-NoProfile','-NonInteractive','-Command',body],{encoding:'utf8',timeout:15000});
    const command=renderWindows(c);
    const parsed=run(`[void][scriptblock]::Create('${command.replaceAll("'","''")}'); Write-Output 'parsed'`);
    assert.equal(parsed.status,0,parsed.stderr);assert.match(parsed.stdout,/parsed/);
    for(const t of c.targets){
      const arch=t.target.endsWith('x64')?9:12;
      const values=`$arch=${arch};$os=[version]'10.0.22631';$status=200;$rc=0;$actualBytes=${t.bytes};$actualHash='${t.sha256}';$valid=$true;$certificate='${t.signer}';`;
      for(const override of ['', '$arch=99', '$os=[version]"6.0"', '$rc=22', '$status=302', '$actualBytes=1', '$actualHash="wrong"', '$valid=$false', '$certificate="wrong"']){
        const result=run(`${values}${override};${select};${checkTransfer};${checkSignature};Write-Output $asset`);
        if(override){assert.notEqual(result.status,0);assert.doesNotMatch(result.stdout,/hexmem-.*exe/);}
        else {assert.equal(result.status,0,result.stderr);assert.equal(result.stdout.trim(),t.name);}
      }
    }
  });
}
