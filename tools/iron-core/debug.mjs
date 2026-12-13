import {join} from 'node:path';
import {writeFile,readFile} from 'node:fs/promises';
import {command,temporary} from './native.mjs';
import {compile,execute} from './compiler.mjs';
import {emit} from './emit.mjs';
import assert from 'node:assert/strict';

// Wrap each evaluated value once. A loop probe runs inside its body.
// Only generated tokens for the trusted conformance suite are executed.
function instrument(ir,lang){
  const {code,mapping}=emit(ir,lang);
  const nodes=new Map(),rows=new Set();
  const walk=body=>body.forEach(n=>{nodes.set(n.id,n);if(n.body)walk(n.body);});
  walk(ir.body);
  const rust=lang==='rust',ruby=lang==='ruby';
  return code.trimEnd().split('\n').map((line,i)=>{
    const id=mapping[i].id,n=nodes.get(id);
    if(!n||rows.has(id))return line;
    rows.add(id);
    const probe=value=>'observe('+id+', '+value+')';
    if(n.op==='each')return line+'\n'+line.match(/^ */)[0]+'  '+probe((ruby?'':'v_')+n.item)+(rust?';':'');
    if(n.op==='set')return line.replace(/ = (.+?)(;?)$/,(_,val,end)=>' = '+probe(val)+end);
    if(n.op==='if')return line.replace(/if (.+?)( \{|:)?$/,(_,val,end)=>'if '+probe(val)+(end||''));
    return rust?line.replace(/Some\((.*)\)$/,(_,val)=>'Some('+probe(val)+')'):
      line.replace(/return (.+)$/,(_,val)=>'return '+probe(val));
  }).join('\n')+'\n';
}

export async function debugFixture(file='shop/app/services/positive_total.rb'){
  if(!['shop/app/services/positive_total.rb','net.rb','short_sum.rb','energy.rb'].includes(file))throw Error('Use a trusted fixture');
  const ir=compile(await readFile(new URL('fixtures/'+file,import.meta.url),'utf8'));
  const inputs=[[2,-3,5],[],[0,1,2,3,4]];
  const expected=inputs.flatMap(xs=>execute(ir,xs).trace.map(({id,value})=>[id,value]));
  return temporary(async dir=>{
    const rust='fn observe<T:std::fmt::Display>(id:u32, value:T)->T{ println!("[{},{}]",id,value);value }\n'+instrument(ir,'rust')+
      'fn main(){'+inputs.map(xs=>'solve(&'+JSON.stringify(xs)+');').join('')+'}';
    const binary=join(dir,process.platform==='win32'?'run.exe':'run');
    await writeFile(join(dir,'main.rs'),rust);
    await command(dir,'rustc',['-Awarnings','main.rs','-o',binary]);
    const ruby='require "json"\ndef observe(id,value)\n puts JSON.generate([id,value])\n value\nend\n'+instrument(ir,'ruby')+JSON.stringify(inputs)+'.each{|xs|'+ir.name+'(xs)}';
    const python='import json\ndef observe(i,v):\n  print(json.dumps([i,v]))\n  return v\n'+instrument(ir,'python')+'for xs in '+JSON.stringify(inputs)+': solve(xs)';
    const runs={rust:await command(dir,binary,[]),ruby:await command(dir,'ruby',['-e',ruby]),python:await command(dir,'python',['-c',python])};
    const events=expected.map(([id,value])=>({id,value}));
    for(const [lang,raw] of Object.entries(runs)){
      const pairs=raw.split(/\r?\n/).map(line=>JSON.parse(line));
      assert.deepEqual(pairs,expected,lang);
      const {mapping}=emit(ir,lang);
      for(const event of events)event[lang]=mapping.find(row=>row.id===event.id).line;
    }
    return events;
  });
}
if(import.meta.main){
  for(const file of ['shop/app/services/positive_total.rb','net.rb','energy.rb','short_sum.rb']){
    const events=await debugFixture(file);
    console.log(file,events.length,'events · Ruby / Rust / Python matched');
  }
}
