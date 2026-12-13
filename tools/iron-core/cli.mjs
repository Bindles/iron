import {readFile} from 'node:fs/promises';
import {compile,execute} from './compiler.mjs';
import {emit} from './emit.mjs';
import {inventory,deconstruct,rebuild} from './inventory.mjs';
import {native} from './native.mjs';
import {compare} from './compare.mjs';
import {differential} from './differential.mjs';
import {profile} from './profiles.mjs';
import {extensions} from './dialects.mjs';
const languageOf=path=>{
  const ext=path.split('.').at(-1).toLowerCase();
  if(!Object.hasOwn(extensions,ext))throw Error('Unknown source extension .'+ext);
  return extensions[ext];
};

async function main(args){
  const [action,path,arg,seed]=args;
  if(['pack','unpack','rename'].includes(action))return (await import('./project.mjs')).projectCommand(args);
  if(!path)throw Error('Use scan <rails-root>, split <ruby>, rebuild <json>, emit <ruby|plan> <target>, run or verify <ruby|plan> <array>.');
  if(action==='scan')return inventory(path);
  const source=await readFile(path,'utf8');
  if(action==='replay'){
    const {lockProgram,replayTest}=await import('./portable.mjs');
    const program=arg?lockProgram(await readFile(arg,'utf8'),languageOf(arg)):undefined;
    const report=replayTest(JSON.parse(source),program);
    if(!report.passed)process.exitCode=1;
    return report;
  }
  if(action==='ownership')return (await import('./ownership.mjs')).explainOwnership(source);
  if(action==='build-up'){
    const {buildUp}=await import('./up-project.mjs');
    const {lock,results}=buildUp(JSON.parse(source),arg?JSON.parse(await readFile(arg,'utf8')):undefined);
    return {lock,results};
  }
  if(action==='split')return deconstruct(source);
  if(action==='rebuild')return rebuild(JSON.parse(source.replace(/^\uFEFF/,'')));
  const language=languageOf(path);
  if(action==='profile'){
    if(language!=='ruby')throw Error('Build profiles require Ruby input.');
    return profile(source,arg);
  }
  if(action==='fuzz')return differential({source,language},{source:await readFile(arg,'utf8'),language:languageOf(arg)},Number(seed??531));
  if(action==='compare')return compare({source,language},{source:await readFile(arg,'utf8'),language:languageOf(arg)});
  if(action==='app'||action==='translate'){
    const {lockProgram,rustApp}=await import('./portable.mjs');
    const locked=lockProgram(source,language);
    if(action==='translate')return locked.project(arg||'up').code;
    const app=rustApp(locked.rust.code);
    if(!arg)return app;
    const {writeFile}=await import('node:fs/promises');
    await writeFile(arg,app,{flag:'wx'});
    return {rust:arg,compile:'rustc --edition=2021 -O '+JSON.stringify(arg)};
  }
  const ir=compile(source,language);
  if(action==='emit')return emit(ir,arg||'rust').code;
  if(action==='ir')return ir;
  const values=JSON.parse(arg||'[2,-3,5]');
  if(action==='run')return execute(ir,values);
  if(action==='verify')return {interpreter:execute(ir,values).result,rust:(await native(source,language,[values]))[0]};
  throw Error('Unknown command.');
}
main(process.argv.slice(2)).then(result=>{
  process.stdout.write(typeof result==='string'?result:JSON.stringify(result,null,2)+'\n');
}).catch(err=>{console.error(err.detail||err.message);process.exitCode=1;});
