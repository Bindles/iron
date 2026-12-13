import {mkdtemp,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {promisify} from 'node:util';
import {execFile} from 'node:child_process';
import {compile,execute,Diagnostic} from './compiler.mjs';
import {emit} from './emit.mjs';

const run=promisify(execFile);
export async function temporary(task){
  const dir=await mkdtemp(join(tmpdir(),'iron-core-'));
  try{return await task(dir);}finally{await rm(dir,{recursive:true,force:true,maxRetries:4});}
}
export async function command(dir,program,args,timeout=30000){
  const {stdout}=await run(program,args,{cwd:dir,timeout,windowsHide:true,maxBuffer:512*1024});
  return stdout.trim();
}
// No source fragments, paths, flags or shell commands from the client.
// Compile only compiler-owned tokens and validated i32 vectors.
export async function native(source,language,vectors){
  const ir=compile(source,language);
  const expected=vectors.map(xs=>execute(ir,xs).result);
  const {code,mapping}=emit(ir,'rust');
  return temporary(async dir=>{
    const binary=join(dir,process.platform==='win32'?'verify.exe':'verify');
    const checks=vectors.map(xs=>'println!("{}", solve(&'+JSON.stringify(xs)+').unwrap());').join('\n');
    await writeFile(join(dir,'main.rs'),code+'fn main(){\n'+checks+'\n}\n');
    try{
      await command(dir,'rustc',['--edition=2021','--error-format=json','-Awarnings','main.rs','-o',binary]);
    }catch(err){
      const messages=String(err.stderr).split('\n').flatMap(s=>{try{return [JSON.parse(s)];}catch{return [];}});
      const issue=messages.find(m=>m.level==='error');
      const loc=issue?.spans?.find(s=>s.is_primary);
      throw new Diagnostic(issue?.message||'Rust compiler unavailable. Check rustc and the linker.',{line:mapping[loc?.line_start-1]?.source},'RUST');
    }
    const actual=(await command(dir,binary,[],5000)).split(/\r?\n/).map(Number);
    if(JSON.stringify(actual)!==JSON.stringify(expected))throw new Diagnostic('Native output disagrees with the interpreter.',{},'MISMATCH');
    return actual;
  });
}
