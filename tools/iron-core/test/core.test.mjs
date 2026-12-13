import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {compile,execute} from '../compiler.mjs';
import {deconstruct,rebuild,inventory} from '../inventory.mjs';
import {emit} from '../emit.mjs';
const source=await readFile(new URL('../fixtures/shop/app/services/positive_total.rb',import.meta.url),'utf8');
const ir=compile(source);
test('spans and immutable history expose the skipped negative branch',()=>{
  const {trace,result}=execute(ir,[2,-3,5]);
  assert.equal(result,7);
  assert.deepEqual(trace.filter(e=>e.line===4).map(e=>e.value),[true,false,true]);
  assert.deepEqual(trace.filter(e=>e.line===5).map(e=>e.locals.total),[2,7]);
  assert.equal(execute(ir,[]).result,0);
});
test('editing plan alters semantics and preserves line links',()=>{
  const plan=emit(ir,'pseudo');
  assert.equal(execute(compile(plan.code.replace('>','<'),'pseudo'),[2,-3,5]).result,-3);
  assert.equal(emit(ir,'rust').mapping.find(m=>m.source===5).id,ir.body[1].body[0].body[0].id);
  assert.throws(()=>compile('guess','pseudo'));
});
test('unsupported behavior is rejected before emission',()=>{
  for(const s of ['eval("1")','x / 2','x.send(:sum)','1.2','x[0]','x.sort!','x.length + nil','x.sum { |n| 1 }','x.each { |a| return a }; 0'])
    assert.throws(()=>compile('def bad(x); '+s+'; end'),e=>!!e.detail?.line);
  assert.throws(()=>compile('def foo('),e=>!!e.detail?.line);
  assert.throws(()=>compile('def foo(x);x.sum;end','go'));
});
test('inputs and arithmetic are bounded',()=>{
  for(const xs of [[1.2],['7'],[2147483647,1],Array(1025).fill(1)])assert.throws(()=>execute(ir,xs));
  assert.equal(execute(ir,Array(200).fill(1)).truncated,true);
});
test('source fragments preserve UTF-8 comments, CRLF and unsupported Rails declarations',()=>{
  const src='# ☕ café\r\nclass A < ApplicationRecord\r\n  validates :name\r\nend\r\n';
  const split=deconstruct(src);
  assert.equal(rebuild(split),src);assert.throws(()=>compile(src));
  split.parts[0]='changed';assert.throws(()=>rebuild(split));
});
test('inventory never counts reconstruction as verification',async()=>{
  const data=await inventory('fixtures/shop');
  assert.deepEqual(data.coverage,{inspected:4,reconstructed:4,candidates:1,verified:0});
  assert.deepEqual(data.files.find(f=>f.gems).gems,['rails','pg']);
});

import {compare} from '../compare.mjs';
test('UP round trips, refuses mutation mistakes, and checks every bounded input',async()=>{
  const up={source:await readFile('fixtures/positive.up','utf8'),language:'up'};
  const original={source,language:'ruby'};
  assert.equal(execute(compile(emit(ir,'up').code,'up'),[2,-3,5]).result,7);
  for(const invalid of ['set total = 0','let total = sum(other)']){
    assert.throws(()=>compile(up.source.replace('let total = 0',invalid),'up'),e=>e.detail.line===3);
  }
  assert.deepEqual([compare(up,original).equal,compare(up,original).checked],[true,781]);
  const result=compare(up,{source:'def net(nums);nums.sum;end',language:'ruby'});
  assert.deepEqual(result.witness.values,[-2]);
  assert.throws(()=>compare(up,original,{bound:9,length:8}));
});
