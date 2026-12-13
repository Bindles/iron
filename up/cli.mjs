#!/usr/bin/env node
import {readFile,writeFile,mkdtemp,rm,copyFile,constants} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {execFileSync} from 'node:child_process';
import {parseUp,runUp,translate} from './index.mjs';
import {buildUp,formatUp} from './project.mjs';

const [action,file,arg]=process.argv.slice(2);
const usage=`UP 0.2 · use one JSON array of positional arguments
  up run file.up '[[2,-3,5]]'
  up trace file.up '[[2,-3,5]]'
  up check file.up
  up fmt file.up
  up emit file.up rust|go|python|ruby|pseudo|app
  up build file.up output
  up test project.json project.lock
  up lock project.json project.lock`;
const json=x=>JSON.stringify(x,null,2)+'\n';
async function main(){
  if(!action||['-h','--help'].includes(action))return usage+'\n';
  if(!file)throw Error(usage);
  const source=await readFile(file,'utf8');
  if(action==='lock'||action==='test'){
    const project=JSON.parse(source);
    const {lock,results}=buildUp(project,action==='test'&&arg?JSON.parse(await readFile(arg,'utf8')):undefined);
    if(action==='lock'){
      if(!arg)return json(lock);
      await writeFile(arg,json(lock),{flag:'wx'});
    }
    return json({passed:results.length,results,locked:!!arg});
  }
  const program=parseUp(source);
  if(action==='check')return program.name+' · '+program.signature+' · '+(program.version===1?'portable':'interpreter')+'\n';
  if(action==='fmt')return formatUp(source);
  if(action==='emit')return translate(source,arg);
  if(action==='build'){
    if(!arg)throw Error('Specify an output file.');
    const code=translate(source,'app');
    const dir=await mkdtemp(join(tmpdir(),'up-'));
    try{
      await writeFile(join(dir,'main.rs'),code);
      const bin=process.platform==='win32'?'app.exe':'app';
      execFileSync('rustc',['--edition=2021','-O','main.rs','-o',bin],{cwd:dir,timeout:60000,windowsHide:true});
      await copyFile(join(dir,bin),arg,constants.COPYFILE_EXCL);
    }finally{await rm(dir,{recursive:true,force:true,maxRetries:3});}
    return 'Built '+arg+'\n';
  }
  if(action!=='run'&&action!=='trace')throw Error(usage);
  const {result,trace,steps,truncated}=runUp(program,JSON.parse(arg||'[]'));
  if(action==='trace')return json({steps,truncated,trace});
  if(result instanceof Map||result instanceof Set){
    if(truncated)throw Error('Object result exceeds trace budget. Inspect a smaller input.');
    return json({root:trace.at(-1).value,heap:trace.at(-1).heap});
  }
  return json(result);
}
try{process.stdout.write(await main());}
catch(error){
  const d=error.detail;
  console.error(d?file+':'+d.line+':'+(d.column||1)+' '+d.code+' '+d.message:error.message);
  process.exitCode=1;
}
