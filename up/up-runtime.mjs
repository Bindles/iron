import {UpError} from './up.mjs';

// V2 takes a positional tuple. Identity belongs to one run, including
// recursive calls. A frame stores references by number, never live objects.
export function runUp(ir,inputs,Diagnostic=UpError){
  const functions=new Map((ir.functions||[ir]).map(f=>[f.name,f]));
  const trace=[],ids=new Map(),records=new Set(),calls=[];
  let steps=0,budget=200000,snapshotBudget=65536,frame=0;
  const fail=(node,reason,code='UP_RUNTIME')=>{
    throw new Diagnostic(reason,{line:node.line,column:node.column,trace},code);
  };
  function charge(node,size=1){
    if((budget-=size)<0)fail(node,'Execution budget exhausted.','LIMIT');
  }
  function int(n,node){
    if(!Number.isInteger(n)||n< -2147483648||n>2147483647)fail(node,'Expected i32.','IR002');
    return n;
  }
  function allocate(obj,node){
    if(!ids.has(obj)){
      if(ids.size>=1024)fail(node,'Too many allocations.','LIMIT');
      ids.set(obj,ids.size+1);
    }
    return obj;
  }
  const ref=x=>ids.has(x)?'@'+ids.get(x):x;
  const entries=x=>x instanceof Set?[...x].entries():x.entries();
  function snapshot(node,val,env){
    if(++steps>20000)fail(node,'Too many steps.','LIMIT');
    if(trace.length>=512||snapshotBudget<0)return;
    const heap=[];
    for(const [obj,id] of ids){
      const size=obj.size??obj.length;
      if((snapshotBudget-=size+1)<0)return;
      heap.push({id:'@'+id,type:records.has(obj)?'record':obj.constructor.name,
        fields:Array.from(entries(obj),([k,v])=>[k,ref(v)])});
    }
    trace.push({id:node.id,line:node.line,name:node.name||node.item,op:node.op,value:ref(val),
      locals:Object.fromEntries(Array.from(env,([k,v])=>[k,ref(v)])),heap,stack:calls.slice()});
  }
  function invoke(fn,args){
    if(calls.length>=48)fail(fn,'Call depth limit reached.','LIMIT');
    calls.push({name:fn.name,frame:++frame});
    const env=new Map(fn.args.map((a,i)=>[a.name,args[i]]));
    function evaluate(e){
      charge(e);
      if(e.op==='int'||e.op==='literal')return e.value;
      if(e.op==='get')return env.get(e.name);
      if(e.op==='call'||e.op==='sum'||e.op==='length'){
        const key=e.name||e.op,params=e.args?e.args.map(evaluate):[args[0]];
        if(functions.has(key))return invoke(functions.get(key),params);
        const [a,b,c]=params;
        switch(key){
          case 'array':return allocate([],e);
          case 'map':return allocate(new Map(),e);
          case 'record':{const r=allocate(new Map(),e);records.add(r);return r;}
          case 'set':return allocate(new Set(),e);
          case 'put':return a.set(b,c);
          case 'get':return a.get(b)??null;
          case 'has':return a.has(b);
          case 'add':return a.add(b);
          case 'same':return a===b;
          case 'borrow':return a;
          case 'copy':charge(e,a.length);return allocate(a.slice(),e);
          case 'push':if(a.length>=1024)fail(e,'Array limit reached.');a.push(b);return a;
          case 'at':if(b<0||b>=a.length)fail(e,'Array index out of range.','INDEX');return a[b];
          case 'sum':charge(e,a.length);return a.reduce((n,v)=>int(n+v,e),0);
          case 'chars':case 'length':
            if(typeof a==='string'){charge(e,a.length);return [...a].length;}
            return a.size??a.length;
          case 'require':if(a===null)fail(e,'Missing value.','MISSING');return a;
          case 'inspect':return null;
          default:fail(e,'External operation stopped.','EFFECT');
        }
      }
      const a=evaluate(e.left),b=evaluate(e.right);
      switch(e.op){
        case '+':return int(a+b,e);
        case '-':return int(a-b,e);
        case '*':return int(a*b,e);
        case '==':return a===b;
        case '!=':return a!==b;
        case '>':return a>b;
        case '<':return a<b;
        case '>=':return a>=b;
        case '<=':return a<=b;
        default:fail(e,'Unknown expression.');
      }
    }
    function visit(body){
      for(const n of body){
        charge(n);
        if(n.op==='each'){
          for(const x of env.get(n.collection||fn.input)){
            env.set(n.item,x);snapshot(n,x,env);
            const result=visit(n.body);
            if(result)return result;
          }
          env.delete(n.item);
        }else{
          const x=evaluate(n.test||n.value);
          if(n.op==='set')env.set(n.name,x);
          snapshot(n,x,env);
          if(n.op==='return')return {value:x};
          if(n.op==='if'&&x){
            const result=visit(n.body);
            if(result)return result;
          }
        }
      }
    }
    const output=visit(fn.body);
    calls.pop();
    return output.value;
  }
  if(!Array.isArray(inputs)||inputs.length!==ir.args.length)fail(ir,'Pass one value per parameter.','TYPE');
  const copies=new Map();
  const args=inputs.map((x,i)=>{
    const type=ir.args[i].type;
    if(type==='i32')return int(x,ir);
    if(type==='[i32]'&&Array.isArray(x)&&x.length<=1024){
      if(!copies.has(x))copies.set(x,allocate(Array.from(x,n=>int(n,ir)),ir));
      return copies.get(x);
    }
    if(type==='str'&&typeof x==='string'&&x.length<=4096&&x.isWellFormed()||
      type==='nil'&&x===null||type==='bool'&&typeof x==='boolean')return x;
    fail(ir,'Expected '+type+' at argument '+(i+1)+'. Only scalar and array inputs can cross this boundary.','TYPE');
  });
  const result=invoke(functions.get(ir.name),args);
  return {result,steps,trace,truncated:trace.length<steps};
}
