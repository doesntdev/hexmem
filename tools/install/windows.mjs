// Interactive Windows PowerShell 5.1 and PowerShell 7. Only a native .exe is fetched.
import { requireCatalog, releaseBase } from './release.mjs';

export function windowsChecks(catalog) {
  const targets = requireCatalog(catalog).targets.filter(t=>t.target.startsWith('windows-'));
  if (!targets.length) return null;
  const cases = targets.map(t => {
    const arch=t.target==='windows-arm64'?12:9;
    return `${arch} { $asset='${t.name}'; $bytes=${t.bytes}; $hash='${t.sha256}'; $publisher='${t.signer}'; $minimum=[version]'${t.minSystem}' }`;
  }).join(' ');
  return {
    select: `switch ($arch) { ${cases} default { throw 'No verified HexMem build for this CPU' } }; if ($os -lt $minimum) { throw 'Unsupported Windows version' }`,
    checkTransfer: "if ($rc -ne 0 -or $status -ne '200' -or $actualBytes -ne $bytes -or $actualHash -ne $hash) { throw 'Incomplete or incorrect HexMem download' }",
    checkSignature: "if (-not $valid -or $certificate -cne $publisher) { throw 'HexMem publisher verification failed' }",
  };
}

export function renderWindows(catalog) {
  const gates=windowsChecks(catalog);
  if(!gates) return null;
  const guarded = [
    '$sid=[System.Security.Principal.WindowsIdentity]::GetCurrent().User',
    '$acl=[System.Security.AccessControl.DirectorySecurity]::new()',
    '$acl.SetAccessRuleProtection($true,$false)',
    "$acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($sid,'FullControl','ContainerInherit,ObjectInherit','None','Allow'))",
    'Set-Acl -LiteralPath $dir -AclObject $acl',
    '$curl=Join-Path ([Environment]::SystemDirectory) curl.exe',
    'Write-Host "Downloading $asset"',
    `$status=& $curl -q -fsSL --proto '=https' --proto-redir '=https' --max-redirs 5 --connect-timeout 15 --max-time 300 --max-filesize $bytes -w '%{http_code}' -o $file "${releaseBase(catalog)}/$asset"`,
    '$rc=$LASTEXITCODE',
    "if ($rc -ne 0) { throw 'HexMem download failed' }",
    '$actualBytes=(Get-Item -LiteralPath $file).Length',
    '$actualHash=(Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash',
    gates.checkTransfer,
    '$sig=Get-AuthenticodeSignature -LiteralPath $file',
    "$valid=$sig.Status -eq 'Valid' -and $null -ne $sig.SignerCertificate",
    "$certificate=''",
    "if ($valid) { $sha=[System.Security.Cryptography.SHA256]::Create(); try { $certificate=[BitConverter]::ToString($sha.ComputeHash($sig.SignerCertificate.RawData)).Replace('-','') } finally { $sha.Dispose() } }",
    gates.checkSignature,
    '& $file setup',
    'if ($LASTEXITCODE -ne 0) { throw "HexMem setup exited with code $LASTEXITCODE" }',
  ];
  const script = [
    "$ErrorActionPreference='Stop'",
    "if ([Console]::IsInputRedirected -or [Console]::IsOutputRedirected) { throw 'Open an interactive Windows PowerShell terminal' }",
    '$arch=(Get-CimInstance Win32_Processor | Select-Object -First 1).Architecture',
    '$os=[version](Get-CimInstance Win32_OperatingSystem).Version',
    gates.select,
    "$base=[Environment]::GetFolderPath('LocalApplicationData')",
    "if (-not [IO.Path]::IsPathRooted($base)) { throw 'No local application data directory' }",
    "$dir=Join-Path $base ('.hexmem-setup.'+[Guid]::NewGuid().ToString('N'))",
    "$file=Join-Path $dir 'hexmem.exe'",
    '$null=New-Item -ItemType Directory -Path $dir -ErrorAction Stop',
    `try { ${guarded.join('; ')} } finally { if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file -Force }; [IO.Directory]::Delete($dir,$false) }`,
  ].join('; ');
  if (/\r|\n/.test(script)) throw new Error('expected a single paste');
  return `& { ${script} }`;
}
