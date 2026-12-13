import {tree,compile,Diagnostic} from './compiler.mjs';
import {readdir,readFile,lstat,realpath} from 'node:fs/promises';
import {resolve,join,relative,sep} from 'node:path';
import {createHash} from 'node:crypto';

// Keep spelling and trivia as independent byte intervals. Prism reports byte offsets,
// so splitting the JS string directly would corrupt non-ASCII source.
export function deconstruct(source){
  const ast=tree(source), bytes=Buffer.from(source);
  const marks=new Set([0,bytes.length]), nodes=[], pending=[[ast,null]];
  while(pending.length){
    const [node,parent]=pending.pop();
    const loc=node.location, start=loc.startOffset, end=start+loc.length;
    marks.add(start);marks.add(end);
    const index=nodes.length;
    nodes.push({parent,kind:node.constructor.name,line:loc.startLine(),start,end});
    for(const child of node.compactChildNodes().reverse())pending.push([child,index]);
  }
  const edges=[...marks].sort((a,b)=>a-b);
  const parts=edges.slice(1).map((end,i)=>bytes.subarray(edges[i],end).toString());
  return {version:1,nodes,parts,sha256:createHash('sha256').update(bytes).digest('hex')};
}
export function rebuild(unit){
  const source=unit.parts.join('');
  if(createHash('sha256').update(source).digest('hex')!==unit.sha256)throw new Diagnostic('Source integrity check failed.');
  return source;
}

export function inspect(path,source){
  const base={path,role:path==='Gemfile'?'dependencies':path.startsWith('config/')?'configuration':path.split('/')[1]};
  try{
    const unit=deconstruct(source);
    const info={...base,reconstructed:rebuild(unit)===source,nodes:unit.nodes.length};
    if(path==='Gemfile'){
      const gems=[...source.matchAll(/^\s*gem\s+['"]([\w.-]+)['"]/gm)].map(m=>m[1]);
      return {...info,status:'retain',reason:'Bundler dependencies',gems};
    }
    if(base.role==='configuration')return {...info,status:'retain',reason:'Rails configuration'};
    try{
      const ir=compile(source);
      return {...info,status:'candidate',method:ir.name,reason:'Portable method. Confirm input contract and run equivalence tests.'};
    }catch(err){
      if(!(err instanceof Diagnostic))throw err;
      const methods=[];
      for(const n of unit.nodes.filter(n=>n.kind==='DefNode')){
        try{methods.push(compile(Buffer.from(source).subarray(n.start,n.end).toString()).name);}
        catch(e){if(!(e instanceof Diagnostic))throw e;}
      }
      return {...info,status:'retain',reason:err.message,line:err.detail.line,extractable:methods};
    }
  }catch(err){
    if(!(err instanceof Diagnostic))throw err;
    return {...base,status:'review',reason:err.message,line:err.detail.line,reconstructed:false};
  }
}

export async function inventory(folder){
  const root=await realpath(resolve(folder)),files=[],skipped=[];
  let count=0;
  async function walk(dir){
    for(const entry of await readdir(dir,{withFileTypes:true})){
      if(++count>10000)throw new Diagnostic('Narrow the scan to a smaller Rails project.');
      const path=join(dir,entry.name), key=relative(root,path).split(sep).join('/');
      if(entry.isSymbolicLink()){skipped.push(key);continue;}
      if(entry.isDirectory()){
        if(key==='app'||key.startsWith('app/')||key==='config'||key==='db/migrate'||key==='db')await walk(path);
        continue;
      }
      if(!entry.isFile()||!(key==='Gemfile'||key==='config/routes.rb'||/^(app\/|db\/migrate\/).*\.rb$/.test(key)))continue;
      const stat=await lstat(path);
      if(!stat.isFile()||stat.size>16384){skipped.push(key);continue;}
      const bytes=await readFile(path);
      if(!bytes.equals(Buffer.from(bytes.toString()))){skipped.push(key);continue;}
      files.push(inspect(key,bytes.toString()));
    }
  }
  await walk(root);
  if(!files.some(f=>f.path==='Gemfile')||!files.some(f=>f.path==='config/routes.rb'))throw new Diagnostic('Expected Gemfile and config/routes.rb in the Rails root.');
  const countBy=predicate=>files.filter(predicate).length;
  return {files,skipped,coverage:{inspected:files.length,reconstructed:countBy(f=>f.reconstructed),
    candidates:countBy(f=>f.status==='candidate'),verified:0}};
}
