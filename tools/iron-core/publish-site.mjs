import {readFile,writeFile,copyFile,mkdir} from 'node:fs/promises';
import {join,resolve,dirname} from 'node:path';
import {fileURLToPath} from 'node:url';
import {build} from 'esbuild';
import {execFileSync} from 'node:child_process';
import {inventory} from './inventory.mjs';
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
const here=dirname(fileURLToPath(import.meta.url));
process.chdir(here);
const out=resolve(here,'../../site/public/iron-core');
const read=p=>readFile(p,'utf8');
const board=await read('BOARD.md'),cards=[];
let phase;
for(const row of board.split('\n')){
  if(row.startsWith('## '))phase=row.slice(3);
  if(/^\| [A-Z]\d\d /.test(row)){
    const [,id,state,title,needs,test]=row.split('|').map(s=>s.trim());
    assert(phase&&test&&['Next','Ready','Active','Verified'].includes(state));
    cards.push({phase,id,state,title,needs,test});
  }
}
const ids=new Set(cards.map(c=>c.id));
assert.equal(ids.size,cards.length);
const evidence=JSON.parse(await read('evidence.json'));
for(const id of Object.keys(evidence))assert(ids.has(id));
for(const c of cards){
  const deps=c.needs.match(/[A-Z]\d\d/g)||[];
  for(const n of deps)assert(ids.has(n));
  c.blocked=deps.filter(id=>cards.find(card=>card.id===id).state!=='Verified');
  if(['Ready','Verified'].includes(c.state))assert.equal(c.blocked.length,0,c.id+' has open dependencies.');
  if(evidence[c.id])c.evidence=evidence[c.id];
}
const {samples:warmSamples,...warm}=JSON.parse(await read('live-results.json'));
const {samples:coldSamples,...cold}=JSON.parse(await read('cold-results.json'));
assert.equal(warmSamples.length,100);
assert.equal(coldSamples.length,100);
const data={cards,verification:JSON.parse(await read('verification-results.json')),rails:JSON.parse(await read('rails-results.json')),graph:await read('fixtures/graph.up'),spec:await read('SPEC.md'),source:await read('fixtures/shop/app/services/positive_total.rb'),
  matrix:JSON.parse(await read('matrix-results.json')),
  warm,cold,
  net:await read('fixtures/net.rb'),scan:await inventory('fixtures/shop')};
await mkdir(out,{recursive:true});
await mkdir('../../target',{recursive:true});
const pack=['pack','--ignore-scripts','--pack-destination','../target','--silent'];
const win=process.platform==='win32';
const npm=join(dirname(process.execPath),'node_modules/npm/bin/npm-cli.js');
const archive=execFileSync(win?process.execPath:'npm',win?[npm,...pack]:pack,{
  cwd:resolve('../../up'),encoding:'utf8'
}).trim();
assert.match(archive,/^bindles-up-[0-9.]+\.tgz$/);
await copyFile(join('../../target',archive),join(out,'up.tgz'));
for(const name of ['site.js','showcase.js'])await copyFile('web/'+name,join(out,name));
for(const name of ['programs.json','programs.wasm'])await copyFile('web/compiled/'+name,join(out,name));
await writeFile(join(out,'style.css'),await read('web/style.css')+'\n'+await read('web/showcase.css'));
await writeFile(join(out,'snapshot.json'),JSON.stringify(data,null,2)+'\n');
process.env.IRON_BROWSER_OUT=out;
await import('./sync.mjs');
await build({entryPoints:['web/labs.js'],bundle:true,format:'esm',outfile:join(out,'labs.js'),minify:true});
const hash=createHash('sha256');
for(const name of ['site.js','labs.js','programs.wasm','programs.json','showcase.js','style.css','core.js','snapshot.json','prism.wasm'])hash.update(await readFile(join(out,name)));
hash.update(await read('web/up.html')).update(await read('web/showcase.html')).update(await read('web/offline.js')).update(await read('web/labs.html')).update(await read('web/index.html'));
const version=hash.digest('hex').slice(0,12);
await writeFile(join(out,'offline.js'),(await read('web/offline.js')).replaceAll('__BUILD__',version));
const html=(await read('web/index.html')).replace('<!-- up -->',await read('web/up.html')).replace('<!-- showcase -->',await read('web/showcase.html')).replace('<!-- labs -->',await read('web/labs.html')).replace('src="site.js"','src="site.js?v='+version+'"').replace('href="style.css"','href="style.css?v='+version+'"');
await writeFile(join(out,'index.html'),html);
for(const folder of process.argv.slice(2)){
  const dest=resolve(folder);
  await mkdir(dest,{recursive:true});
  for(const name of ['index.html','style.css','site.js','labs.js','showcase.js','programs.wasm','programs.json','offline.js','snapshot.json','core.js','prism.wasm','NOTICE.txt','up.tgz'])await copyFile(join(out,name),join(dest,name));
}
console.log(cards.length+' cards, '+cards.filter(c=>c.state==='Verified').length+' verified');
