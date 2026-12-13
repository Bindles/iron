import {nativeSession,command,temporary,rustDiagnostic} from './native.mjs';
import {compile} from './compiler.mjs';
import {emit} from './emit.mjs';
import {readFile,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const source=await readFile('fixtures/shop/app/services/positive_total.rb','utf8');
const {code,mapping}=emit(compile(source),'rust');
const version=await command(process.cwd(),'rustc',['--version']);
// Introduce a compiler defect only in this isolated trusted test file.
await temporary(async dir=>{
  await writeFile(join(dir,'main.rs'),code.replace('checked_add','missing_operation'));
  await assert.rejects(command(dir,'rustc',['--crate-type=lib','--error-format=json','main.rs']),err=>{
    const issue=rustDiagnostic(err.stderr,mapping);
    assert.equal(issue.detail.line,5);
    assert.equal(issue.detail.rustCode,'E0599');
    assert.match(source.split('\n')[issue.detail.line-1],/total \+= n/);
    console.log('Mapped rustc E0599 to positive_total.rb line 5');
    return true;
  });
});
const cold=[],warm=[],reuse=[],run=[];
for(let i=0;i<10;i++){
  await nativeSession(async check=>{
    const first=await check(source,'ruby',[[2,-3,5],[]]);
    assert.deepEqual(first.actual,[7,0]);
    cold.push(first.buildMs);
    const second=await check('# comment\n'+source,'ruby',[[i,-2],[]]);
    assert.equal(second.cached,true);assert.deepEqual(second.actual,[i,0]);
    reuse.push(second.runMs);
    for(let n=1;n<=5;n++){
      const edit=await check(source.replace('total = 0','total = '+n),'ruby',[[2,-3,5]]);
      assert.equal(edit.cached,false);assert.deepEqual(edit.actual,[7+n]);
      warm.push(edit.buildMs);run.push(edit.runMs);
    }
  },{incremental:true});
}
function times(samples){
  samples.sort((a,b)=>a-b);
  const p=n=>+samples[Math.ceil(n*samples.length)-1].toFixed(2);
  return {count:samples.length,p50:p(.5),p95:p(.95)};
}
const report={platform:process.platform,version,unit:'ms',freshBuild:times(cold),incrementalBuild:times(warm),cachedExecution:times(reuse),postEditExecution:times(run)};
console.log(report);
if(process.argv.includes('--record'))await writeFile('native-results.json',JSON.stringify(report,null,2)+'\n');
