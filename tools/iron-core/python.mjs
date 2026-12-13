// Handwritten Python subset. Preserve original line numbers while closing
// indentation scopes on the same line as the next statement.
export function lowerPython(source,Diagnostic){
  const rows=source.split(/\r?\n/),blocks=[],locals=new Set();
  const reserved=new Set('sum len def for if in return and as assert async await break class continue del elif else except finally from global import is lambda nonlocal not or pass raise try while with yield'.split(' '));
  let input,returned=false,indent=false;
  const output=rows.map((raw,index)=>{
    const line=index+1,fail=message=>{throw new Diagnostic(message,{line},'PYTHON');};
    const text=raw.split('#')[0].trimEnd();
    if(!text)return '';
    if(text.includes('\t'))fail('Use spaces for Python indentation.');
    const s=text.trimStart(),level=text.length-s.length;
    if(!input){
      const def=s.match(/^def ([a-z]\w*)\(([a-z]\w*)\):$/);
      if(level||!def||reserved.has(def[1])||reserved.has(def[2]))fail('Start with def name(nums):');
      input=def[2];indent=true;blocks.push({type:'def',level:0});
      return 'def '+def[1]+'('+input+')';
    }
    if(returned||!level)fail('Only one function and one final return are supported.');
    let prefix='';
    if(indent){
      if(level<=blocks.at(-1).level)fail('Indent the block body.');
      blocks.at(-1).body=level;indent=false;
    }else{
      while(blocks.length>1&&level<blocks.at(-1).body){blocks.pop();prefix+='end; ';}
      if(level!==blocks.at(-1).body)fail('Indentation does not match an enclosing block.');
    }
    const expression=(value,comparison=false)=>{
      const tokens=value.match(/[a-z]\w*|\d+|==|!=|<=|>=|[()<>+*-]|\S/g)||[];
      let pos=0;
      const next=()=>tokens[pos++];
      function arithmetic(depth=0){
        if(depth>20)fail('Split this expression into smaller steps.');
        do{
          const token=next();
          if(token==='('){
            arithmetic(depth+1);
            if(next()!==')')fail('Close the parentheses.');
          }else if(['sum','len'].includes(token)&&tokens[pos]==='('){
            if(next()!=='('||next()!==input||next()!==')')fail('Use the input array with sum or len.');
          }else if(token==='-'&&/^(0|[1-9]\d*)$/.test(tokens[pos]))pos++;
          else if(!/^(0|[1-9]\d*)$/.test(token)&&!locals.has(token)&&!blocks.some(b=>b.item===token&&token))
            fail('Use whole numbers, initialized variables, sum or len.');
          if(!['+','-','*'].includes(tokens[pos]))break;
          pos++;
        }while(true);
      }
      arithmetic();
      if(comparison){
        if(!['<','>','<=','>=','==','!='].includes(next()))fail('Expected one comparison.');
        arithmetic();
      }
      if(pos!==tokens.length)fail('Unsupported Python expression.');
      return value.replace(/\b(sum|len)\s*\(\s*(\w+)\s*\)/g,(_,op,x)=>x+(op==='len'?'.length':'.sum'));
    };
    let match=s.match(/^for ([a-z]\w*) in ([a-z]\w*):$/);
    if(match&&match[2]===input){
      if(reserved.has(match[1]))fail('Use a distinct iteration name.');
      blocks.push({type:'for',item:match[1],level});indent=true;
      return prefix+input+'.each do |'+match[1]+'|';
    }
    match=s.match(/^if (.+):$/);
    if(match){
      const predicate=expression(match[1],true);
      blocks.push({type:'if',level});indent=true;
      return prefix+'if '+predicate;
    }
    match=s.match(/^([a-z]\w*)\s*([+*-]?=)\s*(.+)$/);
    if(match){
      const [,key,op,value]=match;
      if(reserved.has(key))fail('Use a distinct scalar name.');
      if(op!=='='&&!locals.has(key))fail('Initialize '+key+' before updating it.');
      const rhs=expression(value);
      locals.add(key);
      return prefix+key+' '+op+' '+rhs;
    }
    if(s.startsWith('return ')&&blocks.length===1){
      returned=true;return prefix+'return '+expression(s.slice(7));
    }
    fail('Expected an assignment, for, if or final return.');
  });
  if(!returned)throw new Diagnostic('End with a return at function indentation.',{line:rows.length},'PYTHON');
  return output.join('\n')+'\nend';
}
