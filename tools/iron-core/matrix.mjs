import assert from 'node:assert/strict';
import {readFile,writeFile} from 'node:fs/promises';
import {languages} from './dialects.mjs';
import {compile,execute} from './compiler.mjs';
import {emit} from './emit.mjs';
import {vectors} from './differential.mjs';

const fixtures=['shop/app/services/positive_total','net','energy','short_sum'];
const inputs=[[],[2,-3,5],[0],[-5,-1],[5,5,5],[1,0,-1,42],...vectors()];
const rows=Object.fromEntries(languages.map(from=>[from,{}]));
const unsupported=[];
for(const name of fixtures){
  const base=compile(await readFile(new URL('./fixtures/'+name+'.rb',import.meta.url),'utf8'));
  const run=ir=>inputs.map(xs=>execute(ir,xs).result);
  const expected=run(base);
  for(const from of languages){
    const a=compile(emit(base,from).code,from);
    // Test the actual pseudocode boundary too, not just an in-memory IR handoff.
    const plan=compile(emit(a,'pseudo').code,'pseudo');
    const up=compile(emit(a,'up').code,'up');
    assert.deepEqual(run(up),expected);
    assert.deepEqual(run(plan),expected);
    for(const to of languages){
      if(from===to)continue;
      const cell=rows[from][to]??={programs:0,checks:0};
      try{
        const result=compile(emit(plan,to).code,to);
        assert.deepEqual(run(result),expected);
        assert.deepEqual(run(compile(emit(up,to).code,to)),expected);
        cell.programs++;
        cell.checks+=inputs.length;
      }catch(e){unsupported.push({name,from,to,reason:e.message.slice(0,140)});}
    }
  }
}
const cells=Object.values(rows).flatMap(row=>Object.values(row));
const report={domain:'Iron canonical array subset v1, source to plan or UP to target, reparsed IR execution only',
  fixtures,seed:531,inputs:inputs.length,pairs:cells.length,passed:cells.filter(c=>c.programs===fixtures.length).length,
  upChecks:cells.reduce((n,c)=>n+c.checks,0),checks:cells.reduce((n,c)=>n+c.checks,0),unsupported,rows};
console.log({...report,rows:undefined});
if(process.argv.includes('--record'))await writeFile('matrix-results.json',JSON.stringify(report,null,2)+'\n');
assert.equal(cells.length,210);
assert.deepEqual(unsupported,[]);
