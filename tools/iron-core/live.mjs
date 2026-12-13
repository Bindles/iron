import {watch} from 'node:fs';
import {createHash} from 'node:crypto';
import {native} from './native.mjs';
import {generateGuest,replaceGuest} from './guest.mjs';
import {readFile} from 'node:fs/promises';
const path=process.argv[2]||'fixtures/shop/app/services/positive_total.rb';
const target=new URL('../../examples/hot-reload/ruby-guest/src/generated.rs',import.meta.url);
let revision=0,queue=Promise.resolve();
async function stage(ticket){
  const source=await readFile(path,'utf8');
  const language=path.endsWith('.up')?'up':'ruby';
  const {output,hash}=generateGuest(source,language);
  const current=await readFile(target,'utf8');
  if(process.env.IRON_EXPECTED_GUEST&&createHash('sha256').update(current).digest('hex')!==process.env.IRON_EXPECTED_GUEST)
    throw Error('The expected guest has changed.');
  const results=await native(source,language,[[2,-3,5],[],[0,-1,9]]);
  if(ticket!==revision||source!==await readFile(path,'utf8'))return;
  if(current.replaceAll('\r\n','\n')!==output)await replaceGuest(output,current);
  console.log('Staged',hash,results);
}
function update(){
  const id=++revision;
  queue=queue.then(()=>stage(id)).catch(err=>{
    console.error('Kept the previous generation.',err.detail||err.message);
    if(!process.argv.includes('--watch'))process.exitCode=1;
  });
}
if(process.argv.includes('--watch')){
  // Watch the parent so an editor's atomic rename does not break observation.
  const {dirname,basename}=await import('node:path');
  let timer;
  watch(dirname(path),(_,file)=>{
    if(!file||file===basename(path)){clearTimeout(timer);timer=setTimeout(update,160);}
  });
}
update();
