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
export async function command(dir,program,args,timeout=30000,env={}){
  const {stdout}=await run(program,args,{cwd:dir,env:{...process.env,...env},timeout,windowsHide:true,maxBuffer:512*1024});
  return stdout.trim();
}
export function rustDiagnostic(stderr,mapping){
  const messages=String(stderr).split('\n').flatMap(s=>{try{return [JSON.parse(s)];}catch{return [];}});
  const issue=messages.find(m=>m.level==='error');
  const loc=issue?.spans?.find(s=>s.is_primary&&s.file_name==='main.rs');
  const row=mapping[loc?.line_start-1];
  return new Diagnostic(issue?.message||'Rust compiler unavailable. Check rustc and the linker.',
    {line:row?.source,operation:row?.id,generatedLine:loc?.line_start,rustCode:issue?.code?.code},'RUST');
}

// Inputs are data. Reuse one private executable for identical generated
// functions, even across input, comment and source language changes.
const harness=String.raw`fn main(){
  let data = std::fs::read_to_string("vectors.txt").unwrap();
  for line in data.lines() {
    let xs: Vec<i32> = line.split_whitespace().map(|n| n.parse().unwrap()).collect();
    println!("{}", solve(&xs).unwrap());
  }
}
`;
export function nativeSession(task,{incremental=false}={}){
  return temporary(async dir=>{
    const binary=join(dir,process.platform==='win32'?'verify.exe':'verify');
    let previous,busy=false;
    async function check(source,language,vectors){
      if(busy)throw new Diagnostic('One native check per session at a time.');
      busy=true;
      try{
        const ir=compile(source,language);
        const expected=vectors.map(xs=>execute(ir,xs).result);
        const {code,mapping}=emit(ir,'rust');
        const cached=code===previous;
        const start=performance.now();
        if(!cached){
          previous=undefined;
          await writeFile(join(dir,'main.rs'),code+harness);
          try{
            await command(dir,'rustc',['--edition=2021','--error-format=json','-Awarnings',...(incremental?['-Cincremental=cache']:[]),'main.rs','-o',binary]);
          }catch(err){throw rustDiagnostic(err.stderr,mapping);}
          previous=code;
        }
        const built=performance.now();
        await writeFile(join(dir,'vectors.txt'),vectors.map(xs=>xs.join(' ')+'\n').join(''));
        const output=await command(dir,binary,[],5000);
        const actual=output?output.split(/\r?\n/).map(Number):[];
        if(JSON.stringify(actual)!==JSON.stringify(expected))throw new Diagnostic('Native output disagrees with the interpreter.',{},'MISMATCH');
        return {actual,cached,buildMs:cached?0:built-start,runMs:performance.now()-built};
      }finally{busy=false;}
    }
    return task(check);
  });
}
export async function native(source,language,vectors){
  return nativeSession(async check=>(await check(source,language,vectors)).actual);
}
