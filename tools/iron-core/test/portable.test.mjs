import {test} from 'node:test';
import assert from 'node:assert/strict';
import {lockProgram,portableTest,replayTest} from '../portable.mjs';
import {languages} from '../dialects.mjs';

const js=`function score(nums) {
  let total = 0;
  for (const n of nums) {
    if (n > 0) {
      total += n;
    }
  }
  return total;
}`;
const inputs={
  javascript:js,
  typescript:js.replace('(nums)','(nums: number[]): number'),
  rust:`fn score(nums: &[i32]) -> i32 {
  let mut total = 0;
  for &n in nums {
    if n > 0 {
      total += n;
    }
  }
  total
}`,
  go:`func score(nums []int32) int32 {
  var total int32 = 0
  for _, n := range nums {
    if n > 0 {
      total += n
    }
  }
  return total
}`
};
test('handwritten scalar loops pass UP round trips and replay on every generated view',()=>{
  for(const [lang,source] of Object.entries(inputs)){
    const locked=lockProgram(source,lang);
    const test=portableTest(locked,[2,-3,5]);
    assert.equal(test.expected,7);
    assert.equal(locked.rust.mapping.find(row=>row.id===4).source,5);
    assert(replayTest(test).passed);
    for(const target of [...languages,'pseudo','up']){
      const next=lockProgram(locked.project(target).code,target);
      assert(replayTest(test,next).passed,target);
    }
    const changed=lockProgram(source.replace('> 0','< 0'),lang);
    const failure=replayTest(test,changed);
    assert.deepEqual([failure.passed,failure.actual,failure.firstChangedStep],[false,-3,3]);
  }
});
test('reject unsupported code and altered recordings',()=>{
  for(const syntax of ['total += f(n);','total++;','total += n ** 2;','total = total + nums[0];','eval(x);']){
    assert.throws(()=>lockProgram(js.replace('total += n;',syntax),'javascript'));
  }
  const saved=portableTest(lockProgram(js,'javascript'),[1]);
  saved.expected=5;
  assert.equal(replayTest(saved).passed,false);
  assert.throws(()=>replayTest({format:'unknown'}));
});
