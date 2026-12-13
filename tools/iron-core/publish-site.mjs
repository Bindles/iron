import {readFile,writeFile,copyFile,mkdir} from 'node:fs/promises';
import {join,resolve,dirname} from 'node:path';
import {fileURLToPath} from 'node:url';
import {inventory} from './inventory.mjs';
import assert from 'node:assert/strict';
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
for(const c of cards)for(const n of c.needs.match(/[A-Z]\d\d/g)||[])assert(ids.has(n));
const data={cards,spec:await read('SPEC.md'),source:await read('fixtures/shop/app/services/positive_total.rb'),
  net:await read('fixtures/net.rb'),scan:await inventory('fixtures/shop')};
await mkdir(out,{recursive:true});
for(const name of ['index.html','style.css','site.js'])await copyFile('web/'+name,join(out,name));
await writeFile(join(out,'snapshot.json'),JSON.stringify(data,null,2)+'\n');
process.env.IRON_BROWSER_OUT=out;
await import('./sync.mjs');
if(process.argv[2]){
  const dest=resolve(process.argv[2]);
  await mkdir(dest,{recursive:true});
  for(const name of ['index.html','style.css','site.js','snapshot.json','core.js','prism.wasm','NOTICE.txt'])await copyFile(join(out,name),join(dest,name));
}
console.log(cards.length+' cards, '+cards.filter(c=>c.state==='Verified').length+' verified');
