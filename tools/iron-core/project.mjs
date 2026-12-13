// Offline, byte-oriented project bundle. All writes are to new paths.
import {readFile,writeFile,readdir,lstat,mkdir} from 'node:fs/promises';
import {resolve,join,dirname} from 'node:path';
import {createHash} from 'node:crypto';
import {tree,compile} from './compiler.mjs';
import {emit} from './emit.mjs';
import {extensions} from './dialects.mjs';

const sha=bytes=>createHash('sha256').update(bytes).digest('hex');
const maxBytes=32*1024*1024,maxFiles=2000;
function checkPath(path){
  if(typeof path!=='string'||path.length>512||path.split('/').some(s=>!s||/[ .]$|[\\:*?"<>|\x00-\x1f]|^\.git$|^(con|prn|aux|nul|com\d|lpt\d)(\.|$)/i.test(s)))
    throw Error('Unsupported project path.');
}
function kind(path,bytes){
  if(/(?:^|\/)(generated|dist|build|target)(?:[./]|$)|\.g\.\w+$|\.bundle\.js$/i.test(path))return 'generated';
  const ext=path.split('.').at(-1).toLowerCase();
  if(!Object.hasOwn(extensions,ext)||bytes.includes(0)||!bytes.equals(Buffer.from(bytes.toString())))return 'opaque';
  return extensions[ext];
}
function seal(files){
  return {format:'iron-project/1',sha256:sha(JSON.stringify(files)),files};
}
function validate(bundle){
  if(bundle?.format!=='iron-project/1'||!Array.isArray(bundle.files)||bundle.files.length>maxFiles||
    seal(bundle.files).sha256!==bundle.sha256)throw Error('Invalid bundle or changed manifest.');
  const seen=new Set();
  let size=0;
  return bundle.files.map(({path,data,sha256,role})=>{
    checkPath(path);
    const key=path.toLowerCase();
    if(seen.has(key))throw Error('Duplicate file '+path);
    seen.add(key);
    const bytes=Buffer.from(data,'base64');
    if((size+=bytes.length)>maxBytes||sha(bytes)!==sha256||kind(path,bytes)!==role)
      throw Error('Invalid file '+path);
    return {path,bytes};
  });
}
export async function pack(root){
  const files=[];
  let total=0;
  async function visit(dir,prefix=''){
    const children=await readdir(dir,{withFileTypes:true});
    for(const entry of children.sort((a,b)=>a.name<b.name?-1:a.name>b.name?1:0)){
      if(entry.name==='.git')continue;
      const path=prefix+entry.name,full=join(dir,entry.name);
      checkPath(path);
      if(entry.isDirectory()){await visit(full,path+'/');continue;}
      if(!entry.isFile())throw Error('Links and special files are unsupported. Check '+path);
      if(files.length>=maxFiles||(total+=(await lstat(full)).size)>maxBytes)throw Error('Select at most 2,000 files and 32 MiB.');
      const bytes=await readFile(full);
      files.push({path,role:kind(path,bytes),sha256:sha(bytes),data:bytes.toString('base64')});
    }
  }
  await visit(resolve(root));
  const bundle=seal(files);validate(bundle);return bundle;
}
export async function unpack(bundle,destination){
  const files=validate(bundle),root=resolve(destination);
  await mkdir(root); // Never merge into an existing checkout.
  for(const {path,bytes} of files){
    const file=join(root,path);
    await mkdir(dirname(file),{recursive:true});
    await writeFile(file,bytes,{flag:'wx'});
  }
  if((await pack(root)).sha256!==bundle.sha256)throw Error('Rebuilt project differs from the bundle.');
  return {files:files.length,sha256:bundle.sha256};
}

// Rename the declaration in explicitly selected, independent implementations.
// This does not assume arbitrary callers can be resolved by text matching.
export function renameUnit(bundle,paths,from,to){
  validate(bundle);
  if(!/^[a-z][a-z0-9_]{0,47}$/.test(to)||to===from||!paths.length)throw Error('Choose a distinct lowercase name and at least one file.');
  const pending=new Set(paths),edits=[];
  const files=bundle.files.map(file=>{
    if(!pending.delete(file.path))return file;
    if(!['ruby','up','pseudo'].includes(file.role))throw Error('Only Ruby, UP and plan declarations can be renamed. Check '+file.path);
    const bytes=Buffer.from(file.data,'base64'),source=bytes.toString();
    const ir=compile(source,file.role);
    if(ir.name!==from)throw Error('Unexpected declaration in '+file.path);
    let offset;
    if(file.role==='ruby')offset=tree(source).statements.body[0].nameLoc.startOffset;
    else{
      const header=source.match(/^[ \t]*(?:fn|FUNCTION) /m);
      offset=Buffer.byteLength(source.slice(0,header.index+header[0].length));
    }
    if(bytes.subarray(offset,offset+from.length).toString()!==from)throw Error('Name span mismatch.');
    const changed=Buffer.concat([bytes.subarray(0,offset),Buffer.from(to),bytes.subarray(offset+from.length)]);
    const after=compile(changed.toString(),file.role);
    if(after.name!==to||emit(after,'rust').code!==emit(ir,'rust').code)throw Error('Operation changed in '+file.path);
    edits.push({path:file.path,line:ir.line,offset,from,to});
    return {...file,data:changed.toString('base64'),sha256:sha(changed)};
  });
  if(pending.size)throw Error('Unknown file '+[...pending][0]);
  return {edits,updated:seal(files)};
}

export async function projectCommand([action,input,output,from,to,...paths]){
  if(action==='pack'){
    const bundle=await pack(input);
    await writeFile(output,JSON.stringify(bundle),{flag:'wx'});
    return {files:bundle.files.length,sha256:bundle.sha256};
  }
  if((await lstat(input)).size>50*1024*1024)throw Error('Bundle too large.');
  const original=JSON.parse(await readFile(input,'utf8'));
  if(action==='unpack')return unpack(original,output);
  const {edits,updated}=renameUnit(original,paths,from,to);
  if(output!=='--preview')await writeFile(output,JSON.stringify(updated),{flag:'wx'});
  return {edits,original:original.sha256,updated:updated.sha256};
}
