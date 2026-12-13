import {parseUp} from './up.mjs';

// One statement per line. Only scalar i32 operations survive the UP check.
// Calls, property access, implicit coercions and arbitrary JS are never run.
const headers={
  javascript:/^function\s+(\w+)\s*\(\s*(\w+)\s*\)\s*\{$/,
  typescript:/^function\s+(\w+)\s*\(\s*(\w+)\s*:\s*number\[\]\s*\)\s*:\s*number\s*\{$/,
  rust:/^(?:pub\s+)?fn\s+(\w+)\s*\(\s*(\w+)\s*:\s*&\[i32\]\s*\)\s*->\s*i32\s*\{$/,
  go:/^func\s+(\w+)\s*\(\s*(\w+)\s+\[\]int32\s*\)\s+int32\s*\{$/
};
const loops={
  javascript:/^for\s*\(\s*const\s+(\w+)\s+of\s+(\w+)\s*\)\s*\{$/,
  rust:/^for\s+&(\w+)\s+in\s+(\w+)\s*\{$/,
  go:/^for\s+_,\s*(\w+)\s*:=\s*range\s+(\w+)\s*\{$/
};
const reserved=new Set('as async await break case const continue default defer do else enum export false fn for func function if import in let loop match mod mut nil null of package pub range return self static struct switch this true type use var where while yield'.split(' '));

export function handwritten(source,language,Diagnostic){
  if(!Object.hasOwn(headers,language))return;
  const rows=source.split(/\r?\n/).map(line=>line.replace(/\/\/.*$/,'').trim());
  const start=rows.findIndex(Boolean),header=rows[start]?.match(headers[language]);
  if(!header)return;
  // Keep canonical sources on the stricter emitter round-trip path.
  if(header[1]==='solve'&&header[2].startsWith('v_'))return;
  const [,name,input]=header,js=['javascript','typescript'].includes(language);
  const rust=language==='rust',go=language==='go';
  const output=rows.map(()=>'');
  let depth=1;
  const fail=(i,reason='Use one supported statement per line.')=>{throw new Diagnostic(reason,{line:i+1},'ADAPTER');};
  function id(s,i){
    if(reserved.has(s)||!/^[a-z][a-z0-9_]{0,47}$/.test(s))fail(i,'Use a lowercase identifier distinct from language keywords.');
    return s;
  }
  output[start]='fn '+id(name,start)+'('+id(input,start)+': [i32]) -> i32';
  function expr(text,i){
    const value=text.trim();
    if(!/^[\w ()+*<>=!\-]+$/.test(value)||/\+\+|--|\*\*|\b\w+\s*\(|\b(?:nil|true|false)\b/.test(value))fail(i,'Use scalar integer arithmetic.');
    if(!js&&/===|!==/.test(value))fail(i);
    return value.replaceAll('===','==').replaceAll('!==','!=');
  }
  for(let i=start+1;i<rows.length;i++){
    let s=rows[i];
    if(!s)continue;
    if(depth===0)fail(i);
    if(s==='}'){output[i]='end';depth--;continue;}
    const loop=s.match(loops[js?'javascript':language]);
    if(loop&&loop[2]===input){
      output[i]='for '+id(loop[1],i)+' in '+input;depth++;continue;
    }
    const branch=s.match(js?/^if\s*\((.+)\)\s*\{$/:/^if\s+(.+)\s*\{$/);
    if(branch){
      if(!/^(?:[^<>=!]+)(?:==?=?|!==?|[<>]=?)[^<>=!]+$/.test(branch[1]))fail(i);
      output[i]='if '+expr(branch[1],i);depth++;continue;
    }
    const semicolon=s.endsWith(';');
    if(semicolon)s=s.slice(0,-1).trimEnd();
    const decl=s.match(js?/^let\s+(\w+)\s*=\s*(.+)$/:rust?/^let\s+mut\s+(\w+)(?:\s*:\s*i32)?\s*=\s*(.+)$/:/^var\s+(\w+)\s+int32\s*=\s*(.+)$/);
    const update=s.match(/^(\w+)\s*([+*-]?)=\s*(.+)$/);
    if(rust&&!semicolon&&depth===1&&!s.startsWith('return ')){
      output[i]='return '+expr(s,i);continue;
    }
    if(!go&&!semicolon)fail(i,'Terminate this statement with a semicolon.');
    if(decl)output[i]='let '+id(decl[1],i)+' = '+expr(decl[2],i);
    else if(update){
      const key=id(update[1],i),rhs=expr(update[3],i);
      output[i]='set '+key+' = '+(update[2]?key+' '+update[2]+' ('+rhs+')':rhs);
    }else if(s.startsWith('return '))output[i]='return '+expr(s.slice(7),i);
    else fail(i);
  }
  const ir=parseUp(output.join('\n'),Diagnostic);
  if(ir.version!==1)fail(start,'This reader accepts the portable integer subset only.');
  return ir;
}
