// Standalone UP parser. No Ruby syntax or VM is involved. The i32 subset
// lowers directly to Iron IR v1. Other types stay in the v2 interpreter.
const types=['i32','[i32]','str','bool','nil','map','record','set','value'];
const priority={'==':1,'!=':1,'>':1,'<':1,'>=':1,'<=':1,'+':2,'-':2,'*':3};
const name=/^[a-z][a-z0-9_]{0,47}$/;
const primitives={
  sum:['[i32]','i32'],length:['collection','i32'],array:['[i32]'],set:['set'],map:['map'],record:['record'],
  put:['dictionary','str','value','map'],add:['set','value','set'],push:['[i32]','i32','[i32]'],
  get:['dictionary','str','value'],has:['set','value','bool'],at:['[i32]','i32','i32'],
  same:['value','value','bool'],chars:['str','i32'],copy:['[i32]','[i32]'],borrow:['[i32]','ref'],
  require:['value','value'],inspect:['value','nil'],write:['value','nil']
};
export class UpError extends Error{
  constructor(message,where,code){super(message);this.detail={message,...where,code};}
}
const fits=(actual,expected)=>actual===expected||expected==='value'&&actual!=='ref'||
  expected==='dictionary'&&['map','record'].includes(actual)||
  expected==='collection'&&['[i32]','map','record','str','set','ref'].includes(actual);
export function parseUp(source,Diagnostic=UpError){
  const encode=new TextEncoder();
  if(typeof source!=='string'||encode.encode(source).length>16384)throw new Diagnostic('Use up to 16 KiB of UP.',{line:1},'LIMIT');
  const functions=new Map(),lines=source.split('\n');
  let offset=0,id=0,rich=false;
  const rows=lines.map((raw,index)=>{
    const tokens=[];
    for(const m of raw.matchAll(/"(?:[^"\\]|\\.)*"|#.*|\[i32\]|[a-zA-Z_]\w*|\d+|->|==|!=|>=|<=|\S/g)){
      if(m[0].startsWith('#'))break;
      tokens.push(m[0]);
    }
    const column=raw.length-raw.trimStart().length+1;
    const row={line:index+1,column,start:offset+column-1,bytes:encode.encode(raw.trim()).length,tokens};
    offset+=encode.encode(raw).length+1;
    return row;
  }).filter(r=>r.tokens.length);
  const fail=(row,message,code='UP02',extra={})=>{
    const {tokens,...where}=row||{line:1};
    throw new Diagnostic(message,{...where,...extra},code);
  };
  const valid=(s,row)=>{
    if(!name.test(s||'')||['nil','true','false','end','return','fn','if','for','let','in'].includes(s))fail(row,'Use a lowercase identifier.');
    return s;
  };
  function signature(row){
    const t=row.tokens.slice();
    t.shift();
    const key=valid(t.shift(),row);
    if(functions.has(key)||Object.hasOwn(primitives,key))fail(row,'Duplicate or reserved function name.');
    const args=[];
    if(t.shift()!=='(')fail(row,'Expected a parameter list.');
    while(t[0]!==')'){
      const arg=valid(t.shift(),row);
      if(t.shift()!==':'||!types.includes(t[0])||args.some(a=>a.name===arg))fail(row,'Expected distinct typed parameters.');
      args.push({name:arg,type:t.shift()});
      if(t[0]===')')break;
      if(t.shift()!==','||t[0]===')')fail(row,'Expected another parameter.');
    }
    if(t.shift()!==')'||t.shift()!=='->'||t.length!==1||!types.includes(t[0]))fail(row,'Expected a return type.');
    const {tokens,...loc}=row;
    functions.set(key,{name:key,args,result:t[0],body:[],...loc});
    if(args.length!==1||args[0].type!=='[i32]'||t[0]!=='i32')rich=true;
  }
  if(rows[0]?.tokens[0]!=='fn')fail(rows[0],'Start with fn name(nums: [i32]) -> i32');
  for(const row of rows)if(row.tokens[0]==='fn')signature(row);
  if(functions.size>1)rich=true;
  let fn,stack,env,returned;
  for(const row of rows){
    const {tokens:t,...loc}=row;
    const [command,key]=t;
    if(command==='fn'){
      if(fn)fail(row,'Close the previous function first.');
      fn=functions.get(key);stack=[{body:fn.body}];returned=false;
      env=new Map(fn.args.map(a=>[a.name,{...a,readonly:true,line:row.line}]));
      continue;
    }
    if(!fn)fail(row,'Expected a function.');
    if(command==='end'&&t.length===1){
      const block=stack.pop();
      if(!block.body.length)fail(row,'Empty block.');
      if(block.item)env.delete(block.item);
      if(!stack.length){
        if(!returned)fail(row,'Return a value before closing the function.');
        fn=null;
      }
      continue;
    }
    if(returned)fail(row,'Close the function after return.');
    if(t.length>256)fail(row,'Split this statement.');
    const node={...loc,id:++id};
    if(id>160||stack.length>9)fail(row,'Too many operations or nested blocks.');
    stack.at(-1).body.push(node);
    let pos=0;
    function expression(min=1,depth=0){
      if(depth>20)fail(row,'Split this expression into smaller steps.');
      let token=t[pos++],e;
      if(token==='('){
        e=expression(1,depth+1);
        if(t[pos++]!==')')fail(row,'Expected a closing parenthesis.');
      }else if(token==='-'||/^\d+$/.test(token)){
        if(token==='-')token='-'+t[pos++];
        if(!/^-?(0|[1-9]\d*)$/.test(token)||+token< -2147483648||+token>2147483647)fail(row,'Expected a signed 32-bit integer.');
        e={op:'int',value:+token,type:'i32'};
      }else if(token?.startsWith('"')||['nil','true','false'].includes(token)){
        let value;
        try{value=token==='nil'?null:JSON.parse(token);}catch{fail(row,'Invalid string literal.');}
        if(typeof value==='string'&&!value.isWellFormed())fail(row,'Invalid Unicode.');
        rich=true;e={op:'literal',value,type:value===null?'nil':typeof value==='boolean'?'bool':'str'};
      }else if(t[pos]==='('){
        pos++;
        const args=[];
        if(t[pos]!==')')do{args.push(expression(1,depth+1));}while(t[pos]===','&&++pos);
        if(t[pos++]!==')')fail(row,'Expected a closing parenthesis.');
        const called=functions.get(token);
        const contract=called?[...called.args.map(a=>a.type),called.result]:Object.hasOwn(primitives,token)?primitives[token]:null;
        if(!contract||contract.length!==args.length+1||args.some((a,i)=>!fits(a.type,contract[i])))
          fail(row,'Check arguments and types for '+token+'.','TYPE');
        if(token==='write'){
          const raw=lines[row.line-1],at=raw.search(/\bwrite\s*\(/);
          const fix=at<0?null:{start:loc.start+encode.encode(raw.slice(loc.column-1,at)).length,bytes:5,expected:'write',replacement:'inspect'};
          fail(row,'External write stopped before evaluation. Use inspect for a local observation.','EFFECT',{fix});
        }
        if(['sum','length'].includes(token)&&args[0].op==='get'&&args[0].name===fn.args[0]?.name&&args[0].type==='[i32]')
          e={op:token,type:'i32'};
        else{rich=true;e={op:'call',name:token,args,type:contract.at(-1)};}
      }else{
        const variable=env.get(token);
        if(!variable)fail(row,'Declare '+(token||'a value')+' before reading it.');
        e={op:'get',name:token,type:variable.type};
      }
      Object.assign(e,loc);
      while(Object.hasOwn(priority,t[pos])&&priority[t[pos]]>=min){
        const op=t[pos++],right=expression(priority[op]+1,depth+1);
        if((e.type!=='i32'||right.type!=='i32')&&(!['==','!='].includes(op)||e.type==='ref'||right.type==='ref'))
          fail(row,'Integer arithmetic requires two i32 values.','TYPE');
        if(e.type!=='i32'||right.type!=='i32')rich=true;
        e={...loc,op,left:e,right,type:priority[op]===1?'bool':'i32'};
      }
      return e;
    }
    function read(start){
      pos=start;
      const e=expression();
      if(pos!==t.length)fail(row,'Unexpected token '+t[pos]+'.');
      return e;
    }
    if(command==='let'||command==='set'){
      valid(key,row);
      const old=env.get(key),declare=command==='let';
      if(t[2]!=='='||declare===!!old)fail(row,declare?'Use set to update an existing value.':'Declare '+key+' with let first.');
      if(old?.readonly)fail(row,'Input and iteration values are read-only.','READ_ONLY',{origin:old.line});
      if(declare&&stack.length!==1)fail(row,'Declare locals before entering a loop or branch.');
      const value=read(3);
      if(old&&old.type!==value.type)fail(row,'The value changes type.','TYPE',{origin:old.line});
      if(!old)env.set(key,{type:value.type,line:row.line,value});
      if(value.type!=='i32')rich=true;
      Object.assign(node,{op:'set',name:key,declare,value});
    }else if(command==='for'&&t.length===4&&t[2]==='in'){
      valid(key,row);
      if(env.has(key)||env.get(t[3])?.type!=='[i32]')fail(row,'Use a fresh item and an integer array.');
      if(t[3]!==fn.args[0]?.name||stack.some(b=>b.item))rich=true;
      env.set(key,{readonly:true,type:'i32',line:row.line});
      Object.assign(node,{op:'each',item:key,collection:t[3],body:[]});stack.push(node);
    }else if(command==='if'){
      const test=read(1);
      if(test.type!=='bool')fail(row,'Use a comparison or a boolean condition.');
      Object.assign(node,{op:'if',test,body:[]});stack.push(node);
    }else if(command==='return'){
      const value=read(1);
      if(value.type==='ref'){
        const binding=env.get(value.name),origin=binding?.line||row.line;
        const raw=lines[origin-1],at=raw.search(/\bborrow\s*\(/);
        const fix=at<0?null:{start:encode.encode(lines.slice(0,origin-1).join('\n')+(origin>1?'\n':'')+raw.slice(0,at)).length,
          bytes:6,expected:'borrow',replacement:'copy'};
        fail(row,'Borrowed array escapes its function. Copying creates one independent array.','BORROW',{origin,fix,copies:1});
      }
      if(!fits(value.type,fn.result))fail(row,'Return '+fn.result+' instead of '+value.type+'.','TYPE');
      if(stack.length===1)returned=true;else rich=true;
      Object.assign(node,{op:'return',value});
    }else fail(row,'Expected let, set, for, if, return or end.');
  }
  if(fn)fail(rows.at(-1),'Missing end.');
  const entry=functions.get('main')||functions.values().next().value;
  return {...entry,version:rich?2:1,source,language:'up',input:entry.args[0]?.name,
    signature:entry.args.map(a=>a.type).join(', ')+' → '+entry.result,
    ...(rich?{functions:[...functions.values()]}:{})};
}
