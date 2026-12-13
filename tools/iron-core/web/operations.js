// Local, deterministic vocabulary. Unknown commands leave the document intact.
export function instruction(text){
  const phrase=text.trim().toLowerCase().replace(/[.,]/g,'').replace(/\s+/g,' ');
  switch(phrase){
    case 'filter square and sum':case 'filter square sum':case 'filter positive square and sum':return {op:'>',square:true};
    case 'filter negative':return {op:'<'};
    case 'filter positive':return {op:'>'};
    case 'square':return {square:true};
    case 'sum':return {square:false};
    case 'undo':return {undo:true};
    default:throw Error('Try “filter, square and sum” or “filter negative”.');
  }
}
export function documentSource({op,square}){
  if(!['>','<','>=','<=','==','!='].includes(op)||typeof square!=='boolean')throw Error('Invalid edit');
  return ['def score(nums)','  total = 0','  nums.each do |n|','    if n '+op+' 0',
    '      total += '+(square?'n * n':'n'),'    end','  end','  total','end',''].join('\n');
}
export function readEdit(engine,text,lang){
  const ir=engine.compile(text,lang);
  const condition=ir.body[1]?.body?.[0];
  const spec={op:condition?.test?.op,square:condition?.body?.[0]?.value?.right?.op==='*'};
  const canonical=x=>engine.emit(x,'rust').code;
  if(canonical(ir)!==canonical(engine.compile(documentSource(spec))))throw Error('Only the comparison and square block can be shared here.');
  return spec;
}
export function merge(base,left,right,resolve={}){
  const changes={},conflicts=[];
  for(const k of ['op','square']){
    if(left[k]===right[k]||right[k]===base[k])changes[k]=left[k];
    else if(left[k]===base[k])changes[k]=right[k];
    else if(['left','right'].includes(resolve[k]))changes[k]=resolve[k]==='left'?left[k]:right[k];
    else conflicts.push(k);
  }
  return {changes,conflicts,operations:{base,left,right}};
}
export function confirmEdit(review,approved){
  if(approved!==true||review.conflicts.length)throw Error('Resolve and confirm before applying');
  documentSource(review.changes);
  return {...review.changes};
}

// A small deterministic scheduler for two read/modify/write tasks.
// Cancellation is checked at every operation boundary.
export function schedule(order){
  const slots={a:{},b:{}},trace=[];
  let counter=0;
  for(const name of order){
    const task=slots[name.at(-1)];
    if(!task||!/^!?[ab]$/.test(name))throw Error('Unknown task');
    if(name.startsWith('!'))task.cancelled=true;
    const op=task.cancelled?'cancel':task.read===undefined?'read':'commit';
    if(task.done)throw Error('Task already completed');
    const race=op==='commit'&&task.read!==counter;
    if(op==='read')task.read=counter;
    if(op==='commit'){counter=task.read+1;task.done=true;}
    trace.push({name,op,counter,race,source:op==='commit'?2:op==='read'?1:0});
  }
  return {trace,counter};
}
