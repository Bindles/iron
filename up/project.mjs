import {createHash} from 'node:crypto';
import {parseUp} from './up.mjs';
import {runUp} from './up-runtime.mjs';
import {isDeepStrictEqual} from 'node:util';

export function formatUp(text){
  let indent=0;
  return text.trim().split(/\r?\n/).map(line=>{
    const body=line.trim();
    if(/^end(?:\s|$)/.test(body))indent=Math.max(0,indent-1);
    const out=body?'  '.repeat(indent)+body:'';
    if(/^(fn|if|for)\s/.test(body))indent++;
    return out;
  }).join('\n')+'\n';
}

// Flat, explicit imports. No implicit access to transitive definitions.
export function buildUp({modules,tests,entry},lock){
  const keys=Object.keys(modules).sort(),units=new Map();
  for(const key of keys){
    if(!/^[a-z]\w*$/.test(key))throw Error('Invalid module name');
    const imports=[],body=formatUp(modules[key]).split('\n').map(s=>{
      const m=s.match(/^use ([a-z]\w*)$/);
      if(!m)return s;
      imports.push(m[1]);return '';
    }).join('\n');
    units.set(key,{body,imports});
  }
  const seen=new Set(),stack=new Set(),order=[];
  function link(key){
    if(stack.has(key))throw Error('Circular import '+key);
    if(seen.has(key))return;
    const unit=units.get(key);
    if(!unit)throw Error('Missing module '+key);
    stack.add(key);unit.imports.forEach(link);stack.delete(key);
    seen.add(key);order.push(key);
  }
  link(entry);
  if(order.length!==keys.length)throw Error('Unreachable module');
  const pins={version:'up-0.2',entry,modules:keys.map(key=>[key,createHash('sha256').update(modules[key]).digest('hex')])};
  if(lock&&!isDeepStrictEqual(pins,lock))throw Error('Lock mismatch');
  let text='';
  const owners=new Map();
  for(const key of order){
    const unit=units.get(key);
    for(const [,name] of unit.body.matchAll(/^fn (\w+)/gm))owners.set(name,key);
    text+=unit.body;
  }
  if(owners.get('main')!==entry)throw Error('Entry must declare main');
  const ir=parseUp(text);
  function check(node,key){
    if(node.op==='call'&&owners.has(node.name)){
      const other=owners.get(node.name);
      if(other!==key&&!units.get(key).imports.includes(other))throw Error('Missing import '+other+' in '+key);
    }
    for(const x of Object.values(node))if(x&&typeof x==='object')check(x,key);
  }
  for(const fn of ir.functions||[ir])check(fn,owners.get(fn.name));
  const results=tests.map(({args,expected})=>{
    const {result}=runUp(ir,args);
    if(!isDeepStrictEqual(result,expected))throw Error('UP test failed for '+JSON.stringify(args));
    return result;
  });
  return {lock:pins,ir,results};
}
