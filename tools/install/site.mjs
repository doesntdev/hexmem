// Only the packaging host handles catalogs. Browsers receive static text and links.
import { execFileSync } from 'node:child_process';
import { mkdirSync,writeFileSync } from 'node:fs';
import { resolve,join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { requireCatalog, releaseBase, readRelease, options } from './release.mjs';
import { renderPosix } from './posix.mjs';
import { renderWindows } from './windows.mjs';

const slot='<!-- hexmem:release -->';
const escape=text=>text.replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;');
const labels={linux:'Linux',macos:'macOS',windows:'Windows'};
const clients={hermes:'Hermes',codex:'Codex CLI',opencode:'OpenCode',claude:'Claude Code'};
function label(target){const [os,arch]=target.split('-');return `${labels[os]} ${arch==='arm64'?'Arm64':'x64'}`;}
function size(bytes){return `${(bytes/1048576).toFixed(1)} MiB`;}

export function renderInstallSection(catalog) {
  const {targets,version}=requireCatalog(catalog);
  const base=releaseBase(catalog);
  const unix=targets.filter(t=>!t.target.startsWith('windows-'));
  const shells=[
    { id:'posix', title:[...new Set(unix.map(t=>labels[t.target.split('-')[0]]))].join(' / '),
      command:renderPosix(catalog),assets:unix },
    { id:'windows', title:'Windows PowerShell', command:renderWindows(catalog),
      assets:targets.filter(t=>t.target.startsWith('windows-')) },
  ].filter(s=>s.command!==null);
  const tabs=shells.map(s=>`<button type="button" aria-controls="platform-${s.id}" data-installer-tab="${s.id}" aria-pressed="false">${s.title}</button>`).join('');
  const panes=shells.map(s=>`<div id="platform-${s.id}" class="installer-panel">
    <div class="snippet">
      <div class="codebar"><span>${s.title}</span>
        <button type="button" class="copy requires-js" data-copy="paste-${s.id}"><svg class="icon" aria-hidden="true"><use href="#copy"/></svg><span>Copy install command</span></button>
      </div>
      <pre tabindex="0" aria-label="${s.title} install command"><code id="paste-${s.id}" data-installer-code>${escape(s.command)}</code></pre>
    </div>
    <p>${s.assets.map(t=>`${label(t.target)} · ${size(t.bytes)}`).join(' &nbsp; / &nbsp; ')}</p>
  </div>`).join('\n');
  const links=targets.map(t=>{
    const supported=Object.entries(t.clients).map(([name,v])=>`${clients[name]} ${v}`).join(', ');
    return `<li><a href="${base}/${t.name}">${label(t.target)} · ${size(t.bytes)}</a><br>${supported}<br><code>SHA-256 ${t.sha256}</code></li>`;
  }).join('\n');
  return `<div class="installer" data-release="${version}">
    <h3>Install HexMem ${version}</h3>
    <p>Paste once in the terminal where your agent runs. The command checks the download before launching setup. No compiler or administrator access needed.</p>
    ${shells.length>1?`<div class="methods requires-js" role="group" aria-label="Choose your terminal">${tabs}</div>`:''}
    ${panes}
    <details><summary>Download and verify manually</summary>
      <p>Verify the <a href="${base}/release.json">catalog</a> with its <a href="${base}/release.json.sig">detached signature</a> and an independently trusted HexMem release key. Match the binary’s SHA-256, then run it with <code>setup</code>.</p>
      <ul>${links}</ul>
      <p><a href="${base}/${catalog.source.name}">Matching source</a> · <a href="${base}/LICENSE">License</a></p>
    </details>
  </div>`;
}

export function installPage(template,catalog) {
  if (template.split(slot).length!==2) throw new Error('expected one release slot');
  // Never allow $-substitution inside the shell source.
  return template.replace(slot,()=>renderInstallSection(catalog))
    .replace('data-source-fallback open','data-source-fallback')
    .replace(/("version": ")3\.[^"\n]+(",\s*"codeRepository")/,(_,a,b)=>a+catalog.version+b);
}

if(process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  try {
    const opts=options(process.argv.slice(2));
    if(!opts.out) throw new Error('provide a new --out directory');
    const catalog=readRelease(opts);
    const tracked=file=>execFileSync('git',['-C',opts.repo,'cat-file','blob',`${catalog.commit}:site/${file}`],{maxBuffer:16*1024*1024});
    const html=installPage(tracked('index.html').toString('utf8'),catalog);
    const cover=tracked('cover.png');const marker=tracked('.nojekyll');
    mkdirSync(opts.out,{recursive:false});
    for(const [name,bytes] of [['index.html',html],['cover.png',cover],['.nojekyll',marker]]) {
      writeFileSync(join(opts.out,name),bytes,{flag:'wx'});
    }
    console.log(`Prepared ${join(opts.out,'index.html')} at ${catalog.commit}. Nothing published.`);
  }catch(e){console.error(`hexmem site: ${e.message}`);process.exitCode=1;}
}
