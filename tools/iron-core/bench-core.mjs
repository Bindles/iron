import {compile,execute} from './compiler.mjs';
import assert from 'node:assert/strict';
const ir=compile('def score(xs)\n s = 0\n xs.each do |x|\n s += xs.sum + x\n end\n s\nend');
const xs=Array.from({length:1024},(_,i)=>i%7);
const expected=xs.reduce((a,b)=>a+b,0)*1025;
const times=[];
for(let i=0;i<70;i++){
  const start=performance.now();
  const run=execute(ir,xs);
  if(i>=10)times.push(performance.now()-start);
  assert.equal(run.result,expected);
  assert.equal(run.steps,2050);
}
times.sort((a,b)=>a-b);
console.log({node:process.version,expected,median:times[30],p95:times[56]});
