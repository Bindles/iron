import {compile,Diagnostic} from './compiler.mjs';
import {emit} from './emit.mjs';

// Keep the exact previous draft if possible. For statement edits, splice
// just changed rows into that draft, and validate the merged meaning again.
export function switchSource(ir,target,draft){
  const equivalent=(a,b)=>emit(a,'rust').code===emit(b,'rust').code;
  let previous;
  if(draft!=null)previous=compile(draft,target);
  if(previous&&equivalent(previous,ir))return draft;
  const generated=emit(previous?{...ir,name:previous.name}:ir,target);
  const verify=text=>{
    if(!equivalent(compile(text,target),ir))throw new Diagnostic('Translation changed an operation. Your draft is untouched.');
    return text;
  };
  if(!previous)return verify(generated.code);
  const old=emit(previous,target);
  if(old.code===draft.replaceAll('\r\n','\n'))return verify(generated.code);
  const rows=draft.split(/\r?\n/),before=old.code.split('\n'),after=generated.code.split('\n');
  const conflict=()=>{throw new Diagnostic('This edit changes the structure of a saved draft. Keep the current view or export it before resetting.');};
  if(before.length!==after.length)conflict();
  const changed=new Set();
  for(const [i,line] of before.entries()){
    if(line===after[i])continue;
    const n=old.mapping[i].source-1;
    if(changed.has(n)||rows[n].includes(';'))conflict();
    changed.add(n);
    const comment=['ruby','up'].includes(target)?rows[n].match(/\s*#.*$/)?.[0]||'':'';
    rows[n]=rows[n].match(/^\s*/)[0]+after[i].trim()+comment;
  }
  return verify(rows.join(draft.includes('\r\n')?'\r\n':'\n'));
}

export function explain(detail,source,mode='beginner'){
  if(mode==='raw')return JSON.stringify(detail,null,2);
  const row=detail.line?source.split(/\r?\n/)[detail.line-1]:'';
  const at=detail.line?'Line '+detail.line+(mode==='developer'&&detail.column?' · column '+detail.column:'')+'  ':'';
  if(mode==='developer')return detail.code+'  '+at+detail.message+(row?'\n'+row:'')+(detail.origin?'\nDeclared on line '+detail.origin:'');
  return at+(detail.help||detail.message);
}

export function previewFix(source,detail){
  if(!detail.fix)return null;
  const {start,bytes,expected,replacement}=detail.fix;
  const buffer=new TextEncoder().encode(source),decode=bytes=>new TextDecoder().decode(bytes);
  if(decode(buffer.slice(start,start+bytes))!==expected)throw new Diagnostic('The source changed. Check the current error again.');
  return decode(buffer.slice(0,start))+replacement+decode(buffer.slice(start+bytes));
}
