// Keep only data needed by the interpreter. No URL, credentials or callback
// can pass into replay. Coverage is scoped to the observed request corpus.
export function sanitize({route,values,status}){
  if(!['/total','/preview'].includes(route)||![200,422].includes(status)||
    !Array.isArray(values)||values.length>1024||values.some(x=>!Number.isInteger(x)||x< -2147483648||x>2147483647))
    throw Error('Invalid capture');
  return {route,status,values:values.slice()};
}
export function simulate(engine,ir,capture){
  const {values,status}=sanitize(capture);
  try{
    const run=engine.execute(ir,values);
    return {status:200,pass:status===200&&run.result===capture.expected,result:run.result,trace:run.trace};
  }catch(e){
    if(e.detail?.code!=='IR002')throw e;
    return {status:422,pass:status===422,line:e.detail.line};
  }
}

export function planRepair(engine,ir,suite,failedId){
  const failing=suite.find(t=>t.id===failedId);
  if(!failing||simulate(engine,ir,failing).pass)throw Error('Attach a failing case');
  const affected=suite.filter(t=>t.spans.some(s=>s.file===failing.file&&s.line===failing.line));
  if(!affected.includes(failing))throw Error('Missing coverage for repair');
  return {failedId,source:ir.source,tests:affected.map(t=>t.id),verify(next){
    const passed=affected.filter(t=>simulate(engine,next,t).pass).map(t=>t.id);
    return {passed,closed:passed.length===affected.length&&next.source!==ir.source};
  }};
}
