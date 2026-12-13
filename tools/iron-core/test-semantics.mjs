import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {explainOwnership} from './ownership.mjs';
import assert from 'node:assert/strict';
import {parseUp} from './up.mjs';
import {runUp} from './up-runtime.mjs';
import {previewFix} from './editing.mjs';
import {assess,approaches,corpus,held,exercise,profilePair,recommend} from './web/approaches.js';
const read=f=>readFileSync(f,'utf8');
const run=(cmd,...args)=>execFileSync(cmd,args,{encoding:'utf8'}).trim();
const ir=parseUp(read('fixtures/graph.up'));
const inputs=[[[2,-3,5],'café🌏'],[[],'漢字'],[[1,2],'missing'],[[1],'é']];
const reference=JSON.parse(run('ruby','-EUTF-8','-rset','-rjson','-e',`
def count(xs,n)
  n == 0 ? 0 : xs[n-1]+count(xs,n-1)
end
puts JSON.generate(JSON.parse(ARGV.first).map do |xs,key|
  shared = xs
  shared << key.length
  fields = {}
  fields[key] = fields
  bag = {key => shared}
  distinct = Set.new([key,key])
  if bag[key].equal?(xs) && fields[key].equal?(fields) && bag["missing"].nil?
    count(xs,xs.length)+distinct.size
  else
    0
  end
end)`,JSON.stringify(inputs)));
assert.deepEqual(inputs.map(args=>runUp(ir,args).result),reference);
const ruby=run('ruby','-e',`
def required(x)
  raise KeyError if x.nil?
end
[true,false].each do |first|
  begin
    first ? required(nil).equal?([].fetch(0)) : [].fetch(0).equal?(required(nil))
  rescue KeyError,IndexError => e
    puts e.class
  end
end`);
assert.deepEqual(ruby.split(/\r?\n/),['KeyError','IndexError']);
for(const [expr,code] of [['require(nil), at(xs,0)','MISSING'],['at(xs,0), require(nil)','INDEX']]){
  const ir=parseUp('fn main(xs: [i32]) -> bool\n return same('+expr+')\nend');
  assert.throws(()=>runUp(ir,[[]]),e=>e.detail.code===code);
}
const cases=[...corpus,...held],vectors=JSON.stringify(cases.map(([xs,t])=>[xs,t]));
for(const [kind,code] of Object.entries(approaches)){
  const result=assess(kind,cases);
  assert.equal(result.detected,kind);assert(result.pass);
  const expected=result.results.map(r=>r.result);
  assert.deepEqual(JSON.parse(run('ruby','-rjson','-e',code.ruby+'\nputs JSON.generate(JSON.parse(ARGV.first).map{|xs,t|pair(xs,t)})',vectors)),expected);
  assert.deepEqual(JSON.parse(run('python','-c',code.python+'\nimport json,sys\nprint(json.dumps([pair(*args) for args in json.loads(sys.argv[1])]))',vectors)),expected);
}
assert.equal(exercise().first,0);
const old=profilePair('pairs'),fast=profilePair('index');
assert.equal(recommend(old,fast),'accept');
assert.equal(recommend(fast,old),'reject slowdown');
assert.equal(recommend(old,{...fast,valid:false}),'reject mismatch');
console.log('Ruby parity, 2 approaches × 9 cases × 3 runtimes',old,fast);
const before='# café\nfn main(xs: [i32]) -> [i32]\n  let ys = borrow(xs)\n  return ys\nend';
const {detail}=await explainOwnership(before);
assert.equal(detail.rustCode,'E0515');
assert.equal(detail.line,4);assert.equal(detail.origin,3);
assert.equal(detail.copies,1);
const fixed=previewFix(before,detail);
assert.deepEqual(runUp(parseUp(fixed),[[3]]).result,[3]);
const after=await explainOwnership(fixed);
assert(after.compiled);assert.equal(after.copies,1);
console.log('E0515 mapped to UP borrow and return lines. One owned copy compiled.');
