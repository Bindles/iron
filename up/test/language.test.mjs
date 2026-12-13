import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {run,translate,parseUp} from '../index.mjs';
import {buildUp,formatUp} from '../project.mjs';
const read=name=>readFileSync(new URL('../examples/'+name,import.meta.url),'utf8');

test('execute and compile the same source with no Iron checkout',()=>{
  const source=read('positive.up');
  assert.equal(run(source,[[2,-3,5]]).result,7);
  assert.equal(run(formatUp(source),[[]]).result,0);
  assert.match(translate(source,'app'),/fn main/);
  assert.match(translate(source,'python'),/def solve/);
  assert.throws(()=>run(source,[[2147483647,1]]),e=>e.detail.code==='IR002');
});
test('standalone collection runtime and diagnostics',()=>{
  assert.equal(run(read('graph.up'),[[2,-3,5],'café🌏']).result,10);
  assert.throws(()=>translate(read('graph.up')),/interpreter-only/);
  assert.throws(()=>parseUp(read('borrow.up')),e=>e.detail.code==='BORROW'&&e.detail.line===4);
});
test('three independently pinned modules',()=>{
  const report=buildUp(JSON.parse(read('modules.json')),JSON.parse(read('modules.lock')));
  assert.deepEqual(report.results,[8,0]);
});
