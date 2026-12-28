import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import { fixture } from './fixtures.mjs';
import { installPage, renderInstallSection } from './site.mjs';
import { renderWindows } from './windows.mjs';
import { renderPosix } from './posix.mjs';

const template=readFileSync(new URL('../../site/index.html',import.meta.url),'utf8');
const decode = text => text.replaceAll('&lt;','<').replaceAll('&gt;','>').replaceAll('&amp;','&');

test('clipboard equals visible text',async()=>{
  const catalog=fixture(['linux-x64','macos-arm64','windows-x64']).verified();
  const html=installPage(template,catalog);
  // Exercise the actual inline binding using only local, transparent DOM primitives.
  const controls=[...html.matchAll(/data-installer-tab="(posix|windows)"/g)].map(([,shell])=>({
    dataset:{installerTab:shell},setAttribute(_,v){this.pressed=v;},addEventListener(_,fn){this.click=fn;},
  }));
  const panels={};const codes={};
  for(const [,name,encoded] of html.matchAll(/id="paste-(posix|windows)" data-installer-code>([^<]+)<\/code>/g)){
    panels[`platform-${name}`]={hidden:false};codes[`paste-${name}`]={textContent:decode(encoded)};
  }
  assert.equal(controls.length,2);
  const events=[];let clipboard;let selected;
  const buttons=[...html.matchAll(/data-copy="(paste-(?:posix|windows))"/g)].map(([,name])=>({
    dataset:{copy:name},querySelector(){return {};},addEventListener(_,fn){this.click=fn;},
  }));
  const context={get:key=>panels[key]||codes[key]||{},all:query=>query==='[data-installer-tab]'?controls:buttons,
    press:(group,b)=>group.forEach(x=>x.setAttribute('aria-pressed',String(x===b))),mark:()=>{},
    navigator:{platform:'Win32',clipboard:{writeText:async s=>{clipboard=s;events.push('copy');}}},
    document:{createRange:()=>({selectNodeContents:el=>{selected=el.textContent;}})},
    window:{getSelection:()=>({removeAllRanges(){},addRange(){}})},clearTimeout(){},setTimeout(){}};
  const script=html.split('// Begin command controls')[1].split('// End command controls')[0];
  runInNewContext(script,context);
  assert.equal(panels['platform-windows'].hidden,false);assert.equal(panels['platform-posix'].hidden,true);
  for(const tab of controls){
    tab.click();const shell=tab.dataset.installerTab;
    assert.equal(panels[`platform-${shell}`].hidden,false);assert.equal(tab.pressed,'true');
    const button=buttons.find(b=>b.dataset.copy===`paste-${shell}`);assert.ok(button);
    await button.click();assert.equal(clipboard,codes[button.dataset.copy].textContent);
    assert.equal(clipboard,shell==='posix'?renderPosix(catalog):renderWindows(catalog));
  }
  context.navigator.clipboard.writeText=async()=>{throw new Error('denied');};
  await buttons[1].click();assert.equal(selected,codes[buttons[1].dataset.copy].textContent);
  assert.equal(events.length,2);
});

test('source and demo survive with no release or no JavaScript',()=>{
  assert.doesNotMatch(template,/data-copy="paste-/);
  const catalog=fixture(['linux-x64']).verified();const page=installPage(template,catalog);
  assert.doesNotMatch(page,/data-copy="paste-windows"/);
  assert.match(page,/cargo run --release --locked/);assert.match(page,/id="demo"/);
  assert.match(page,/href="https:\/\/github.com\/doesntdev\/hexmem\/releases\/download\/v3.1.0\/hexmem-3.1.0-linux-x64"/);
  assert.ok(renderInstallSection(catalog).includes(catalog.targets[0].sha256));
  assert.throws(()=>installPage(page,catalog),/slot/);
  assert.throws(()=>renderInstallSection({...catalog}));
});
