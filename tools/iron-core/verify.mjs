// Only checked-in, trusted Ruby fixtures are run by Ruby. The web API never
// hands learner-supplied Ruby to a VM.
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {readFile,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {compile,execute} from './compiler.mjs';
import {emit} from './emit.mjs';
import {command,native,temporary} from './native.mjs';
import {vectors,differential} from './differential.mjs';
import {extraTargets} from './extra-targets.mjs';

const rubyRoot=new URL('../../../Codefield-Current/leetcode-extension/',import.meta.url);
const {DefaultRubyVM}=createRequire(new URL('package.json',rubyRoot))('@ruby/wasm-wasi/dist/browser');
const {vm}=await DefaultRubyVM(await WebAssembly.compile(await readFile(new URL('node_modules/@ruby/4.0-wasm-wasi/dist/ruby+stdlib.wasm',rubyRoot))));
const cases=[[],[2,-3,5],[0],[-5,-1],[5,5,5],[1,0,-1,42]];
cases.push(...vectors());
const metrics=[];
for(const path of ['shop/app/services/positive_total.rb','net.rb','energy.rb','short_sum.rb']){
  const source=await readFile(new URL('./fixtures/'+path,import.meta.url),'utf8');
  const ir=compile(source);
  const ruby=code=>JSON.parse(vm.eval(code+'\n'+JSON.stringify(cases)+'.map { |input| '+ir.name+'(input) }.inspect').toString());
  const expected=ruby(source);
  assert.deepEqual(cases.map(v=>execute(ir,v).result),expected);
  assert.deepEqual(ruby(emit(ir,'ruby').code),expected);
  const plan=compile(emit(ir,'pseudo').code,'pseudo');
  const up=compile(emit(ir,'up').code,'up');
  assert.deepEqual(cases.map(v=>execute(up,v).result),expected);
  assert.deepEqual(cases.map(v=>execute(plan,v).result),expected);
  assert.deepEqual(await native(source,'ruby',cases),expected);
  await temporary(async dir=>{
    const py=emit(ir,'python').code+'\nprint([solve(xs) for xs in '+ JSON.stringify(cases)+'])\n';
    await writeFile(join(dir,'run.py'),py);
    assert.deepEqual(JSON.parse(await command(dir,'python',['run.py'])),expected);
    const go=emit(ir,'go').code+'\nfunc main(){\n'+cases.map(xs=>'println(solve([]int64{'+xs.join(',')+'}))').join('\n')+'\n}';
    await writeFile(join(dir,'run.go'),go.replace('package main','package main\nimport "fmt"').replaceAll('println(','fmt.Println('));
    assert.deepEqual((await command(dir,'go',['run','run.go'],90000)).split(/\s+/).map(Number),expected);
  });
  if(process.argv.includes('--extended')){
    await extraTargets(ir,cases,expected);
    console.log(ir.name,'also agreed on JS, TypeScript, C, C++ and C#');
  }
  const samples=[];
  for(let i=0;i<100;i++){
    const start=performance.now();
    const parsed=compile(source);
    for(const input of cases)execute(parsed,input);
    samples.push(performance.now()-start);
  }
  samples.sort((a,b)=>a-b);
  metrics.push({method:ir.name,inputs:cases.length,p50Ms:+samples[49].toFixed(3),p95Ms:+samples[94].toFixed(3)});
  console.log(ir.name,cases.length,'inputs agreed across original Ruby, regenerated Ruby, IR, UP, plan, Rust, Python and Go');
}
const fixture=async path=>({source:await readFile(new URL('./fixtures/'+path,import.meta.url),'utf8'),language:'ruby'});
const reduction=await differential(await fixture('shop/app/services/positive_total.rb'),await fixture('net.rb'));
assert.deepEqual(reduction.values,[-1]);
const report={seed:531,platform:process.platform,node:process.version,operation:'warm parse and 36 IR executions, 100 batches per method',budgetP95Ms:10,metrics,reduction};
console.log(report);
assert.ok(metrics.every(row=>row.p95Ms<=report.budgetP95Ms),'Warm IR batch exceeded performance budget');
if(process.argv.includes('--record'))await writeFile('verification-results.json',JSON.stringify(report,null,2)+'\n');
