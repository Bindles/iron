import {documentSource,instruction,merge,confirmEdit,readEdit,schedule} from './operations.js';
import {exercise,assess,approaches,profilePair,recommend} from './approaches.js';
import {simulate,planRepair} from './replay.js';

export function start(engine,data){
  const el=name=>document.getElementById(name);
  const text=(name,value)=>{el(name).textContent=value;};
  const click=(name,action)=>{el(name).onclick=action;};
  const button=(parent,label,action)=>{
    const b=document.createElement('button');
    b.textContent=label;b.onclick=action;el(parent).append(b);
  };
  click('save-local',async()=>{
    try{
      text('offline','Saving the editor and lessons…');
      await navigator.serviceWorker.register('./offline.js',{updateViaCache:'none'});
      await navigator.serviceWorker.ready;
      text('offline','Saved on this device. Reopen this page offline.');
    }catch{text('offline','Local storage unavailable. Keep this tab open to work offline.');}
  });
  let doc={op:'>',square:false},history=[],review;
  function invalidate(){
    review=null;el('keep').hidden=el('take').hidden=true;el('accept').disabled=true;
    text('review-log','');
  }
  function display(){
    invalidate();
    const ir=engine.compile(documentSource(doc));
    const run=engine.execute(ir,[2,-3,5]);
    text('score','Filter n '+doc.op+' 0  →  '+(doc.square?'square  →  ':'')+'sum = '+run.result);
    text('block-code',engine.emit(ir,'ruby').code);
    el('blocks').lastElementChild.disabled=!history.length;
  }
  function commit(next){
    history.push(doc);doc=next;display();
  }
  function command(phrase){
    try{
      const edit=instruction(phrase);
      if(edit.undo){doc=history.pop()||doc;display();}
      else commit({...doc,...edit});
      text('voice',phrase);
    }catch(e){text('voice',e.message);}
  }
  for(const b of el('blocks').children)b.onclick=()=>command(b.textContent);
  click('apply-words',()=>command(el('words').value));
  click('listen',async()=>{
    const Speech=window.SpeechRecognition||window.webkitSpeechRecognition;
    const unavailable=()=>text('voice','On-device English recognition is unavailable. Use the buttons or type a command.');
    try{
      if(!Speech?.available||!('processLocally' in Speech.prototype)||
        await Speech.available({langs:['en-US'],processLocally:true})!=='available')return unavailable();
      const mic=new Speech();
      mic.processLocally=true;mic.lang='en-US';mic.onerror=unavailable;
      mic.onresult=e=>command(e.results[0][0].transcript);
      mic.start();text('voice','Listening on this device…');
    }catch{unavailable();}
  });
  click('share',()=>{
    invalidate();
    const lang=el('peer-lang').value;
    el('peer').value='# base '+JSON.stringify(doc)+'\n'+engine.emit(engine.compile(documentSource(doc)),lang).code;
  });
  el('peer').oninput=el('peer-lang').onchange=invalidate;
  function inspect(choice){
    invalidate();
    try{
      const [head,...lines]=el('peer').value.split('\n');
      const base=JSON.parse(head.replace(/^# base /,''));
      documentSource(base);
      const theirs=readEdit(engine,lines.join('\n'),el('peer-lang').value);
      review=merge(base,doc,theirs,{op:choice});
      const conflict=review.conflicts.length>0;
      el('keep').hidden=el('take').hidden=!conflict;
      el('accept').disabled=conflict;
      text('review-log',conflict?'Conflict at the comparison. Yours '+doc.op+' · theirs '+theirs.op:
        'Preview · confirmation required\n'+documentSource(review.changes));
    }catch(e){text('review-log','Cannot merge. '+e.message);}
  }
  click('review',()=>inspect());click('keep',()=>inspect('left'));click('take',()=>inspect('right'));
  click('accept',()=>commit(confirmEdit(review,true)));
  display();

  const {failure,first,fixed}=exercise();
  const progress=new Set();
  try{for(const key of JSON.parse(localStorage.getItem('iron.mastery.1')||'[]'))if(['pairs','index','prediction'].includes(key))progress.add(key);}catch{}
  const approach=el('approach'),lang=el('lesson-lang');
  function lesson(){
    const method=approaches[approach.value];
    text('lesson-code',method[lang.value]);
    text('hint',method.hint);
    text('mastery',progress.size+' / 3 milestones · '+[...progress].join(' · '));
    try{localStorage.setItem('iron.mastery.1',JSON.stringify([...progress]));}catch{}
  }
  text('challenge','Input ['+failure.xs+'], target '+failure.t+'. The broken version stores the current index before looking up the complement. Predict its first result.');
  for(const answer of ['yes','no'])click(answer,()=>{
    if(answer==='yes')progress.add('prediction');
    text('why',(answer==='yes'?'Correct. ':'Try again. ')+'At lookup '+(first+1)+' the broken method finds index '+failure.trace[first].i+'. The fixed method '+(fixed[first].hit?'finds a pair.':'finds nothing until a different item arrives.'));
    lesson();
  });
  click('grade',()=>{
    const run=assess(approach.value);
    if(run.pass)progress.add(run.detected);
    el('grades').hidden=false;
    text('grades',run.results.map(r=>(r.passed?'✓ ':'× ')+JSON.stringify(r.xs)+' → '+JSON.stringify(r.result)).join('\n'));
    lesson();
  });
  lang.onchange=lesson;
  approach.onchange=()=>{lesson();el('grades').hidden=true;el('revert').disabled=true;advise();};
  lesson();
  const pins={};
  let saved;
  function advise(){
    const current=approach.value,other=current==='pairs'?'index':'pairs';
    el('optimize').disabled=true;
    if(!pins[current]||!pins[other])return;
    const decision=recommend(pins[current],pins[other]);
    text('advice','First changed operation · '+pins[current].first+' → '+pins[other].first+'. '+(decision==='accept'?'Switch to '+other+' after 4 held-out checks.':decision+'. Keep '+current+'.'));
    el('optimize').disabled=decision!=='accept';
  }
  for(const key of ['index','pairs'])click('pin-'+key,()=>{
    pins[key]=profilePair(key);
    const graph=el('timing');graph.replaceChildren();
    const maximum=Math.max(...Object.values(pins).map(p=>p.median));
    for(const run of Object.values(pins)){
      const label=document.createElement('p'),bar=document.createElement('meter');
      label.textContent=run.first+' × '+run.cost.toLocaleString()+' · '+run.median.toFixed(3)+' ms median';
      bar.max=maximum||1;bar.value=run.median;bar.ariaLabel=label.textContent;
      graph.append(label,bar);
    }
    advise();
  });
  click('optimize',()=>{
    saved=approach.value;approach.value=saved==='index'?'pairs':'index';approach.onchange();el('revert').disabled=false;
  });
  click('revert',()=>{approach.value=saved;approach.onchange();});
  for(const [id,order] of Object.entries({race:['a','b','a','b'],serial:['a','a','b','b'],cancel:['a','b','!b','a']})){
    click(id,()=>{
      const {trace,counter}=schedule(order);
      text('schedule',trace.map(e=>e.name+' · '+(e.source?'L'+e.source:'boundary')+' '+e.op+' → '+e.counter+(e.race?'  lost update':'')).join('\n')+
        '\n'+(id==='serial'?'Serial order':'Order changed at step 2')+' · final '+counter);
    });
  }
  el('race').click();
  const {rails,ruby,sqlite,ledger,orders,suite}=data.rails;
  text('versions','Rails '+rails+' · Ruby '+ruby+' · SQLite gem '+sqlite+'. Recorded locally. Replay runs in memory.');
  text('ledger','Orders · '+orders.posts+' POSTs, '+orders.inserts+' inserts, '+orders.reads+' reads\n'+[...orders.ledger,...ledger].map(row=>row.route+'  '+row.event+(row.total?'  '+row.matches+'/'+row.total:'')).join('\n'));
  const good=engine.compile(data.source),bad=engine.compile(data.net);
  function capture(record){
    el('spans').replaceChildren();
    for(const s of record.spans)button('spans',s.label,()=>text('span',s.evidence+' · '+s.file+'  L'+s.line+'\n'+s.text));
    el('spans').firstChild.click();
    const run=simulate(engine,good,record);
    text('replayed','['+record.values+'] → HTTP '+run.status+(run.line?' · overflow on line '+run.line:' · result '+run.result));
  }
  for(const record of suite)button('captures',record.id,()=>capture(record));
  capture(suite[0]);
  click('attach',()=>{
    const card=planRepair(engine,bad,suite,suite[0].id);
    const title=card.failedId+' · expected 7, received '+simulate(engine,bad,suite[0]).result+'\nHandler tests · '+card.tests.join(', ');
    text('card',title+'\nOpen · net sum failed');
    el('card').hidden=false;el('repair').disabled=false;
    click('repair',()=>{
      const checked=card.verify(good);
      text('card',title+'\n'+(checked.closed?'Closed · passed ':'Open · passed ')+checked.passed.join(', '));
      el('repair').disabled=checked.closed;
    });
  });
}
