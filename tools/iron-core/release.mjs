import {readFileSync,writeFileSync,mkdirSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {isDeepStrictEqual} from 'node:util';
import {compile} from './compiler.mjs';
import {emit} from './emit.mjs';

const windows=process.platform==='win32';
const ext=windows?'dll':process.platform==='darwin'?'dylib':'so';
export const binary='iron_total'+(windows?'.exe':'');
const read=file=>readFileSync(file,'utf8').replaceAll('\r\n','\n');
const hash=data=>createHash('sha256').update(data).digest('hex');
const native='iron_total.'+ext;
const source=read('fixtures/shop/app/services/positive_total.rb');
const files=Object.fromEntries(['iron_total.mjs','iron_total.py','iron_total.rb','iron_total.gemspec','http.mjs','index.html'].map(
  key=>[key,read('bindings/'+key).replaceAll('%EXT%',ext)]));
files['iron_total.rs']='#![allow(unused_parens, unused_mut)]\n'+emit(compile(source),'rust').code+read('bindings/lib.rs');
const toolchain=execFileSync('rustc',['-vV'],{encoding:'utf8'}).trim().replaceAll('\r','');
const options=['--edition=2021','-O','-Cpanic=abort','-Ccodegen-units=1'];
const commands=[
  ['--crate-type=cdylib','--target=wasm32-unknown-unknown','-o','iron_total.wasm'],
  ['--crate-type=cdylib','-o',native],
  ['--cfg','iron_cli','-o',binary]
].map((args,i)=>['iron_total.rs',...options,...(i&&windows?['-Cstrip=symbols','-Clink-arg=/Brepro','-Clink-arg=/DEBUG:NONE']:[]),...args]);
const pins={name:'iron_total',version:'0.1.0',abi:1,contract:'i32[0..1024] -> checked i32',toolchain,commands,
  ruby:hash(source),inputs:Object.fromEntries(Object.entries(files).map(([k,v])=>[k,hash(v)]))};
const json=x=>JSON.stringify(x,null,2)+'\n';
const lock='fixtures/release.lock.json';
export function verifyRelease(dir,expected){
  const actual=JSON.parse(read(join(dir,'provenance.json')));
  if(!isDeepStrictEqual(actual,expected)||!isDeepStrictEqual(actual.pins,pins))throw Error('Unexpected provenance');
  for(const [name,digest] of Object.entries({...pins.inputs,...actual.artifacts})){
    if(hash(readFileSync(join(dir,name)))!==digest)throw Error('Digest mismatch '+name);
  }
}
export function buildRelease(dir,{pin=false}={}){
  const expected=pin?null:JSON.parse(read(lock));
  if(!pin&&!isDeepStrictEqual(expected.pins,pins))throw Error('Release pin mismatch. Review compiler, target, wrappers and source.');
  mkdirSync(dir,{recursive:true});
  for(const [name,body] of Object.entries(files))writeFileSync(join(dir,name),body);
  for(const args of commands)execFileSync('rustc',args,{cwd:dir});
  const artifacts=Object.fromEntries([native,binary,'iron_total.wasm'].map(k=>[k,hash(readFileSync(join(dir,k)))]));
  const manifest={pins,artifacts};
  writeFileSync(join(dir,'provenance.json'),json(manifest));
  verifyRelease(dir,expected||manifest);
  if(pin)writeFileSync(lock,json(manifest));
  return manifest;
}
if(import.meta.main){
  console.log(buildRelease(resolve('../../target/iron-package'),{pin:process.argv.includes('--pin')}).artifacts);
}
