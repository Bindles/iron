import {readFile,writeFile,mkdir} from 'node:fs/promises';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {lockProgram} from './portable.mjs';
import {temporary,command,rustDiagnostic} from './native.mjs';
import {execute} from './compiler.mjs';
import assert from 'node:assert/strict';
const digest=bytes=>createHash('sha256').update(bytes).digest('hex');
const read=file=>readFile('fixtures/'+file,'utf8').then(t=>t.replaceAll('\r',''));
const positive=await read('shop/app/services/positive_total.rb');
const examples=[positive,await read('net.rb'),await read('energy.rb'),await read('short_sum.rb')];
const all=new Map();
for(const source of [...examples,...['>','<','>=','<=','==','!='].flatMap(op=>[-1,0,1,2,3,4,5].map(n=>positive.replace('> 0',op+' '+n)))]){
  const locked=lockProgram(source,'ruby');
  all.set(digest(locked.rust.code),locked);
}
const programs=[...all.values()];
const modules=programs.map(({rust},i)=>'mod case'+i+' {\n'+rust.code+'}').join('\n');
const dispatch=programs.map((_,i)=>i+' => case'+i+'::solve(xs),').join('\n');
const wrapper=`
static mut INPUT: [i32; 1024] = [0; 1024];
#[no_mangle]
pub extern "C" fn buffer() -> *mut i32 {
    std::ptr::addr_of_mut!(INPUT).cast()
}
#[no_mangle]
pub unsafe extern "C" fn calculate(case: u32, count: usize) -> i64 {
    if count > 1024 { return i64::MIN; }
    let xs = std::slice::from_raw_parts(buffer(), count);
    match case {
        ${dispatch}
        _ => None
    }.map(i64::from).unwrap_or(i64::MIN)
}`;
await temporary(async dir=>{
  await writeFile(join(dir,'programs.rs'),modules+wrapper);
  await command(dir,'rustc',['programs.rs','--edition=2021','--crate-type=cdylib','--target=wasm32-unknown-unknown','-Awarnings','-Copt-level=z','-Cstrip=symbols','-Cpanic=abort','-o','programs.wasm']);
  const wasm=await readFile(join(dir,'programs.wasm'));
  const {instance:{exports:api}}=await WebAssembly.instantiate(wasm);
  const input=new Int32Array(api.memory.buffer,api.buffer(),1024);
  for(const [id,program] of programs.entries()){
    for(const values of [[],[-1,0,1],[2,-3,5],[5,2,-1,1,3]]){
      input.set(values);
      assert.equal(Number(api.calculate(id,values.length)),execute(program.ir,values).result);
    }
  }
  // Ask rustc about the concrete operands of a failing replay. No user tokens.
  const diagnosticSource='const RESULT: i32 = 2147483647i32 + 1i32;';
  await writeFile(join(dir,'main.rs'),diagnosticSource);
  let diagnostic;
  try{await command(dir,'rustc',['--error-format=json','--crate-type=lib','main.rs']);}
  catch(e){diagnostic=rustDiagnostic(e.stderr,[]).detail;}
  assert.equal(diagnostic.rustCode,'E0080');
  const report={rustc:await command(dir,'rustc',['-V']),examples,keys:[...all.keys()],sha256:digest(wasm),
    overflow:{source:diagnosticSource,code:diagnostic.rustCode,message:diagnostic.message}};
  await mkdir('web/compiled',{recursive:true});
  await writeFile('web/compiled/programs.wasm',wasm);
  await writeFile('web/compiled/programs.json',JSON.stringify(report,null,2)+'\n');
  console.log(programs.length,'Rust programs ·',wasm.length,'bytes ·',report.overflow);
});
