import {compile,execute,Diagnostic} from './compiler.mjs';
import {emit} from './emit.mjs';

// UP is the exchange format. A projection must reparse to the same checked
// Rust lowering before it can be exported. Source spans stay on the input IR.
export function lockProgram(source,language){
  const ir=compile(source,language);
  if(ir.version!==1)throw new Diagnostic('Collection programs currently run in the UP interpreter. Open the debugger for heap replay.');
  const original=emit(ir,'rust');
  const up=emit(ir,'up');
  const canonical=compile(up.code,'up');
  const locations=new Map(original.mapping.map(row=>[row.id,row.source]));
  const lower=target=>{
    const view=emit(canonical,target);
    for(const row of view.mapping)row.source=locations.get(row.id)??ir.line;
    return view;
  };
  const rust=lower('rust');
  if(original.code!==rust.code)throw new Diagnostic('UP changed this operation. Export paused.');
  const views=new Map([['rust',rust],['up',up]]);
  function project(target){
    if(!views.has(target)){
      const out=lower(target);
      if(emit(compile(out.code,target),'rust').code!==rust.code)throw new Diagnostic('This target does not preserve the program.');
      views.set(target,out);
    }
    return views.get(target);
  }
  return {ir,up,rust,project};
}

// A test can travel without a browser, an account or a compiler cache.
// Store the observable operations, so format-only changes do not break it.
export function portableTest(program,values){
  const {result,trace,steps,truncated}=execute(program.ir,values);
  return {format:'iron-case/1',up:program.up.code,values:values.slice(),expected:result,
    steps,truncated,events:trace.map(({id,op,value})=>[id,op,value])};
}
export function replayTest(test,program){
  if(test?.format!=='iron-case/1')throw new Diagnostic('Unknown regression case.');
  const actual=portableTest(program??lockProgram(test.up,'up'),test.values);
  const first=actual.events.findIndex((event,i)=>JSON.stringify(event)!==JSON.stringify(test.events?.[i]));
  const sameTrace=first===-1&&test.events?.length===actual.events.length&&actual.steps===test.steps&&actual.truncated===test.truncated;
  return {passed:actual.expected===test.expected&&sameTrace,expected:test.expected,actual:actual.expected,
    firstChangedStep:first>=0?first+1:sameTrace?null:actual.events.length+1,truncated:actual.truncated};
}

export {rustApp} from '../../up/generate.mjs';
