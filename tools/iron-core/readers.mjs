import {dialects,expand} from './dialects.mjs';
import {emit} from './emit.mjs';
import {lowerPython} from './python.mjs';
import {handwritten} from './braced.mjs';

const existing={
  python:{head:'def solve(@):',each:'for % in @:',test:'if ?:',sum:'sum(@)',length:'len(@)',semi:''},
  rust:{head:'pub fn solve(@: &[i32]) -> Option<i32> {',each:'for &% in @ {',local:'let mut ',sum:'@.iter().copied().try_fold(0i32, i32::checked_add)?',length:'(@.len() as i32)'},
  go:{head:'func solve(@ []int64) int64 {',each:'for _, % := range @ {',sum:'totalOf(@)',length:'int64(len(@))',semi:''}
};
const names=/\bv_[a-z][a-z0-9_]{0,47}\b/g;
const operators={add:'+',sub:'-',mul:'*'};

// Read the statement and expression grammar, then require a canonical round
// trip. This second check also validates helpers, block scope, indentation,
// declaration kinds and evaluation order before any program is accepted.
export function readDialect(source,language,compile,Diagnostic){
  const direct=handwritten(source,language,Diagnostic);
  if(direct)return remapLines(direct,source,language);
  if(language==='python'&&!source.startsWith('def solve(v_')){
    const ir=compile(lowerPython(source,Diagnostic),'ruby');
    return remapLines(ir,source,language);
  }
  const d=Object.hasOwn(existing,language)?existing[language]:dialects[language];
  const raw=source.replaceAll('\r\n','\n').trimEnd().split('\n');
  const fail=(line,reason='Use the generated '+language+' subset. Check the syntax and two-space indentation.')=>{
    throw new Diagnostic(reason,{line},'ADAPTER');
  };
  const header=language==='go'?(raw[1]?.startsWith('func totalOf(')?2:1):d.before?.length||0;
  const end=raw.length-(d.after?.length||0);
  const head=raw[header]?.trim(),input=head?.match(names)?.[0];
  if(!input||head!==expand(d.head,input))fail(header+1,'Expected '+expand(d.head,'v_nums')+' with a v_ array parameter.');
  const lowered=raw.map(()=>'');
  lowered[header]='def solve('+input.slice(2)+')';
  let pyDepth=1;
  function expression(s,line){
    let x=s.replaceAll(expand(d.sum,input),input+'.sum').replaceAll(expand(d.length,input),input+'.length');
    if(language==='rust')x=x.replace(/(-?\d+)i32/g,'$1').replace(/\)\.checked_(add|sub|mul)\(/g,(_,op)=>' '+operators[op]+' (').replaceAll(')?','))');
    if(language==='go')x=x.replace(/int64\((-?\d+)\)/g,'$1');
    if(d.literal)x=x.replace(/(\d+)(?:_i64|L)\b/g,'$1');
    if(language==='lua')x=x.replaceAll('~=','!=');
    if(!/^[\w. ()+*<>=!\-]+$/.test(x)||x.length>4096||x.split('(').length>100)fail(line);
    return x.replace(names,name=>name.slice(2));
  }
  for(let i=header+1;i<end;i++){
    const s=raw[i].trim(),line=i+1;
    const expr=x=>expression(x,line);
    if(!s)fail(line);
    let prefix='';
    if(language==='python'){
      const depth=(raw[i].length-raw[i].trimStart().length)/2;
      if(!Number.isInteger(depth)||depth<1||depth>pyDepth)fail(line);
      prefix='end; '.repeat(pyDepth-depth);
      pyDepth=depth+(s.endsWith(':')?1:0);
    }
    const statement=text=>{lowered[i]=prefix+text;};
    if(s===(d.end||'}')||language==='elixir'&&s==='end)'){statement('end');continue;}
    if(language==='go'&&s.startsWith('_ = '))continue;
    if(language==='elixir'&&(s==='else'||/^\{[\w, ]*\}$/.test(s)))continue;
    if(d.item&&s.startsWith('for (int i = ')){
      const item=raw[i+1]?.match(names)?.[0];
      if(!item)fail(line);
      statement(input.slice(2)+'.each do |'+item.slice(2)+'|');
      i++;
      continue;
    }
    const simple=language==='elixir'?s.replace(/^\{[\w, ]*\} = /,''):s;
    const loop=language==='elixir'?simple.match(/^Enum\.reduce\(.+, fn (v_\w+), /)?.[1]:
      s.match(names)?.find(item=>expand(d.each,input,item)===s);
    if(loop){statement(input.slice(2)+'.each do |'+loop.slice(2)+'|');continue;}
    if(simple.startsWith('if ')){
      statement('if '+expr(simple.slice(3).replace(/(?: \{|:| then| do)$/,'')));
      continue;
    }
    const body=s.replace(/;$/,'');
    const set=body.match(/^(?:(?:let mut|let|local|int64_t|long long|long|var) )?v_(\w+)(?:: Long)? :?= (.+)$/);
    if(set)statement(set[1]+' = '+expr(set[2]));
    else if(language==='rust'&&s.startsWith('Some(')&&s.endsWith(')'))statement('return '+expr(s.slice(5,-1)));
    else if(body.startsWith('return '))statement('return '+expr(body.slice(7)));
    else if(language==='elixir')statement('return '+expr(body));
    else fail(line);
  }
  if(language==='python')lowered.push('end');
  let ir;
  try{ir=compile(lowered.join('\n'),'ruby');}
  catch(e){
    if(!(e instanceof Diagnostic))throw e;
    fail(Math.min(raw.length,e.detail.line||1),e.detail.message);
  }
  const expected=emit(ir,language).code.trimEnd().split('\n');
  for(let i=0;i<Math.max(raw.length,expected.length);i++)if(raw[i]?.trimEnd()!==expected[i])fail(i+1);
  return remapLines(ir,source,language);
}
export function remapLines(ir,source,language){
  const raw=source.split(/\r?\n/);
  // Lowered byte offsets are not source offsets. Use original statement
  // boundaries for the mapped line and never report invented token columns.
  const starts=[0];
  for(const row of source.split('\n'))starts.push(starts.at(-1)+new TextEncoder().encode(row+'\n').length);
  function remap(node){
    if(!node||typeof node!=='object')return;
    if(node.line){
      const row=raw[node.line-1],indent=row.length-row.trimStart().length;
      node.start=starts[node.line-1]+indent;node.column=indent+1;node.bytes=new TextEncoder().encode(row.trim()).length;
    }
    for(const child of Object.values(node))remap(child);
  }
  remap(ir);
  return {...ir,source,language};
}
