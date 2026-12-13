import test from 'node:test';
import assert from 'node:assert/strict';
import {compile,execute} from '../compiler.mjs';
import {emit} from '../emit.mjs';
import {languages} from '../dialects.mjs';
import {switchSource,previewFix} from '../editing.mjs';

const ruby='# keep this\ndef score(xs)\n  a = -2\n  xs.each do |x|\n    if x != 0\n      a = a - (x * 2)\n    end\n  end\n  a + xs.length + xs.sum\nend\n';
test('nested arithmetic, negative constants, length, sum and inequality survive each adapter',()=>{
  const ir=compile(ruby);
  for(const lang of languages){
    const code=emit(ir,lang).code;
    const parsed=compile(code,lang);
    assert.equal(execute(parsed,[3,-1,0]).result,-1,lang);
    assert.equal(emit(parsed,'rust').code,emit(ir,'rust').code,lang);
    assert.throws(()=>compile(code+'unexpected()\n',lang),lang);
    if(lang!=='ruby')assert.throws(()=>compile(code.replace(/v_xs/,'v_unrelated'),lang),lang);
  }
  assert.throws(()=>compile(ruby,'typescript'));
  assert.throws(()=>compile(ruby,'constructor'));
  const go=emit(ir,'go').code;
  assert.throws(()=>compile(go.replace('total += v','total -= v'),'go'),e=>e.detail.line===2);
});
test('editing never loses comments or silently replaces another operation',()=>{
  const ir=compile(ruby);
  const translated=compile(switchSource(ir,'python'),'python');
  assert.equal(switchSource(translated,'ruby',ruby),ruby);
  assert.throws(()=>switchSource(compile('def shorter(xs); xs.sum; end'),'ruby',ruby),/structure/);
});
test('fixes handle UTF-8 byte offsets and reject stale source',()=>{
  const source='# café 🐈\ndef total(xs)\n  n = "12"\n  n + xs.sum\nend';
  let detail;
  try{compile(source);}catch(e){detail=e.detail;}
  assert.equal(detail.line,3);
  assert.equal(execute(compile(previewFix(source,detail)),[2]).result,14);
  assert.throws(()=>previewFix(source.replace('12','99'),detail));
  assert.throws(()=>compile('def f(xs)\n  xs = 4\n  5\nend'),e=>e.detail.origin===1&&e.detail.line===2);
});

test('handwritten Python tracks four-space blocks and rejects changed scope and effects',()=>{
  const source='# café\ndef score(nums):\n    a = 0\n    for n in nums:\n        if n > 0:\n            a += n\n    return a';
  const ir=compile(source,'python');
  assert.equal(execute(ir,[2,-3,5]).result,7);
  assert.equal(ir.body.at(-1).line,7);
  for(const replacement of ['a += print(n)','a += 1.0','a += n // 2','a += sum(other)','a += n ** 2']){
    assert.throws(()=>compile(source.replace('a += n',replacement),'python'));
  }
  assert.throws(()=>compile(source.replace('    return','  return'),'python'));
});
