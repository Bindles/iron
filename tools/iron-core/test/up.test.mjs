import test from 'node:test';
import assert from 'node:assert/strict';
import {parseUp} from '../up.mjs';
import {runUp} from '../up-runtime.mjs';
import {buildUp,formatUp} from '../up-project.mjs';
import {previewFix} from '../editing.mjs';
import {compile,execute} from '../compiler.mjs';
import {emit} from '../emit.mjs';
import {readFileSync} from 'node:fs';
const fixture=name=>readFileSync(new URL('../fixtures/'+name,import.meta.url),'utf8');

test('portable heap identities, cycles, Unicode code points, recursion and fork isolation',()=>{
  const ir=parseUp(fixture('graph.up')),input=[2,-3,5];
  const a=runUp(ir,[input,'café🌏']),b=execute(ir,[[1],'漢']);
  assert.equal(a.result,10);assert.equal(b.result,3);
  assert.deepEqual(input,[2,-3,5]);
  assert.equal(a.trace[0].heap[0].fields.length,3);
  assert.equal(a.trace[1].heap[0].fields.length,4);
  assert.equal(a.trace[1].locals.shared,a.trace[1].locals.xs);
  assert(a.trace.some(e=>e.stack.length===6));
  assert(a.trace.at(-1).heap.some(obj=>obj.type==='record'&&obj.fields[0][1]===obj.id));
  assert.throws(()=>emit(ir,'rust'),/interpreter-only/);
  assert.throws(()=>runUp(ir,[Array(60).fill(1),'a']),/depth/);
  assert.throws(()=>runUp(ir,[[],false]),/Expected str/);
  assert.throws(()=>parseUp(fixture('graph.up').replace('chars(key)','chars(xs)')),/types/);
});
test('errors preserve left-to-right order and stop before effects',()=>{
  const program=expr=>parseUp('fn main(xs: [i32]) -> bool\n  return same('+expr+')\nend');
  for(const [expr,code] of [['require(nil), at(xs, 0)','MISSING'],['at(xs, 0), require(nil)','INDEX']])
    assert.throws(()=>runUp(program(expr),[[]]),e=>e.detail.code===code&&e.detail.line===2);
  assert.throws(()=>parseUp('fn main() -> nil\n return write(1)\nend'),e=>e.detail.code==='EFFECT');
});
test('borrow and effect edits round trip on original UTF-8 spans',()=>{
  for(const [code,text] of [['BORROW','fn main(xs: [i32]) -> [i32]\n let ys = borrow(xs)\n return ys\nend'],
    ['EFFECT','fn main() -> nil\n return write("é")\nend']]){
    const before='# café🌏\r\n'+text;
    assert.throws(()=>parseUp(before),e=>{
      assert.equal(e.detail.code,code);
      const fixed=previewFix(before,e.detail);
      const {result}=runUp(parseUp(fixed),code==='BORROW'?[[1]]:[]);
      assert.deepEqual(result,code==='BORROW'?[1]:null);
      const {expected,replacement}=e.detail.fix;
      assert.equal(fixed.replace(replacement,expected),before);
      return true;
    });
  }
});
test('explicit three-module lock, comments, test failures and import visibility',()=>{
  const app=JSON.parse(fixture('modules.json')),lock=JSON.parse(fixture('modules.lock'));
  assert.deepEqual(buildUp(app,lock).results,[8,0]);
  const text=formatUp(app.modules.score);
  assert.equal(formatUp(text),text);assert.match(text,/ # include negatives/);
  const changed=structuredClone(app);changed.modules.math+='\n';
  assert.throws(()=>buildUp(changed,lock),/Lock/);
  changed.tests[0].expected=10;
  assert.throws(()=>buildUp(changed),/test failed/);
  app.modules.app=app.modules.app.replace('score(xs)','twice(sum(xs))');
  assert.throws(()=>buildUp(app),/Missing import/);
});
test('checked totals are lazy, per run, and report the first executed overflow',()=>{
  const ir=compile('def test(xs)\n s=0\n if xs.length > 2\n s=xs.sum\n end\n s\nend');
  assert.equal(execute(ir,[2147483647,1]).result,0);
  assert.throws(()=>execute(ir,[2147483647,1,-1]),e=>e.detail.line===4);
  assert.equal(execute(ir,[1,2,3]).result,6);
  assert.equal(execute(ir,[2,3,4]).result,9);
});
