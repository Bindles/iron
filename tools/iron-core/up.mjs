// UP v0.1 is a portable surface syntax. Preserve lines for diagnostics.
// Only emit closed forms into the existing syntax checker.
export function lowerUp(source,Diagnostic){
  const fail=(message,line)=>{throw new Diagnostic(message,{line},'UP01');};
  let input,depth=0,returned=false;
  const declared=new Set();
  return source.split(/\r?\n/).map((raw,i)=>{
    const line=i+1, s=raw.split('#',1)[0].trim();
    if(!s)return '';
    if(!input){
      const m=s.match(/^fn ([a-z]\w*)\(([a-z]\w*):\s*\[i32\]\)\s*->\s*i32$/);
      if(!m)fail('Start with fn name(nums: [i32]) -> i32',line);
      input=m[2];depth=1;
      return 'def '+m[1]+'('+input+')';
    }
    if(!depth)fail('Only one function per UP file.',line);
    if(s==='end'){
      if(--depth===0&&!returned)fail('Return an integer before closing the function.',line);
      return 'end';
    }
    if(returned)fail('Close the function with end after return.',line);
    const expr=text=>{
      if(!/^[\w ()+*<>!=\-]+$/.test(text))fail('Use integer operations, sum(nums) or length(nums).',line);
      return text.replace(/\b(sum|length)\((\w+)\)/g,(_,op,name)=>{
        if(name!==input)fail('Expected the array '+input+'.',line);
        return name+'.'+op;
      });
    };
    let m=s.match(/^(let|set) ([a-z]\w*) = (.+)$/);
    if(m){
      if(m[1]==='let'){
        if(declared.has(m[2]))fail('Use set to change an existing value.',line);
        declared.add(m[2]);
      }else if(!declared.has(m[2]))fail('Declare '+m[2]+' with let first.',line);
      return m[2]+' = '+expr(m[3]);
    }
    m=s.match(/^for ([a-z]\w*) in (\w+)$/);
    if(m&&m[2]===input){depth++;return input+'.each do |'+m[1]+'|';}
    if(s.startsWith('if ')){depth++;return 'if '+expr(s.slice(3));}
    if(s.startsWith('return ')&&depth===1){returned=true;return 'return '+expr(s.slice(7));}
    fail('Expected let, set, for, if, return or end.',line);
  }).join('\n');
}
