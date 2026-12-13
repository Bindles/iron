import test from 'node:test';
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {compile,execute} from '../compiler.mjs';
import {emit} from '../emit.mjs';
import {merge,confirmEdit,documentSource,instruction,readEdit,schedule} from '../web/operations.js';
import {assess,exercise,held,recommend} from '../web/approaches.js';
const engine={compile,emit};
const base={op:'>',square:false};
const ir=spec=>compile(documentSource(spec));
const inLang=(spec,lang)=>emit(ir(spec),lang).code;
const run=spec=>execute(ir(spec),[2,-3,5]);
test('independent Ruby block and Python text revisions converge after explicit resolution',()=>{
  const left=readEdit(engine,inLang({...base,op:'<',square:true},'ruby'),'ruby');
  const right=readEdit(engine,inLang({...base,op:'>='},'python'),'python');
  const conflict=merge(base,left,right);
  assert.deepEqual(conflict.conflicts,['op']);
  assert.throws(()=>confirmEdit(conflict,true));
  const resolved=merge(base,left,right,{op:'right'});
  assert.throws(()=>confirmEdit(resolved,false));
  const accepted=confirmEdit(resolved,true);
  assert.deepEqual(accepted,{op:'>=',square:true});
  const peers=['ruby','python'].map(lang=>execute(compile(inLang(accepted,lang),lang),[2,-3,5]));
  assert.equal(peers[0].result,29);
  const history=peer=>peer.trace.map(({id,op,value})=>[id,op,value]);
  assert.deepEqual(history(peers[0]),history(peers[1]));
  assert.deepEqual(merge(base,{...base,square:true},right).changes,accepted);
  assert.throws(()=>readEdit(engine,inLang(base,'ruby').replace('> 0','> 4'),'ruby'));
});
test('speech vocabulary maps to checked, reversible blocks',()=>{
  let vocabulary=['filter square and sum','filter negative','filter positive','square','sum','undo'];
  if(process.env.IRON_SPEECH_TEST){
    const spoken=execFileSync('pwsh',['-NoProfile','-File','voice.ps1','-SelfTest'],{encoding:'utf8'}).trim().split(/\r?\n/);
    assert.deepEqual(spoken,vocabulary);
    vocabulary=spoken;
  }
  let current=base;
  const history=[];
  const values=vocabulary.map(phrase=>{
    const command=instruction(phrase);
    if(command.undo)current=history.pop();
    else{history.push(current);current={...current,...command};}
    const rust=compile(inLang(current,'rust'),'rust');
    assert.equal(execute(rust,[2,-3,5]).result,run(current).result);
    return run(current).result;
  });
  assert.deepEqual(values,[29,9,29,29,7,29]);
  assert.throws(()=>instruction('unknown'));
});
test('replay distinguishes cancellation, ordering and lost update',()=>{
  const serial=schedule(['a','a','b','b']);
  const race=schedule(['a','b','a','b']);
  assert.deepEqual(race,schedule(['a','b','a','b']));
  assert.equal(race.trace.at(-1).race,true);assert.equal(race.counter,1);
  assert.equal(serial.counter,2);
  assert.equal(serial.trace.findIndex((e,i)=>e.name!==race.trace[i].name),1);
  const cancel=schedule(['a','b','!b','a']);
  assert.equal(cancel.trace[2].op,'cancel');
  assert.equal(cancel.counter,1);assert(!cancel.trace.some(e=>e.race));
});
test('trace-driven prediction and recommendation guards',()=>{
  assert.deepEqual(exercise().failure.result,[0,0]);
  for(const method of ['index','pairs'])assert(assess(method,held).pass);
  assert(!assess('index',undefined,true).pass);
  const fast={valid:true,cost:10,median:1,sink:1},slow={...fast,cost:100,median:2};
  assert.equal(recommend(fast,slow),'reject slowdown');
  assert.equal(recommend(slow,{...fast,sink:2}),'reject mismatch');
});
