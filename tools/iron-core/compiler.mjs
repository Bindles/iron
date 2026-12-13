import { loadPrism } from '@ruby/prism';
import {runUp} from './up-runtime.mjs';
import {parseUp} from './up.mjs';
import {languages} from './dialects.mjs';
import {readDialect,remapLines} from './readers.mjs';

const parse = await loadPrism();
const kind = node => node?.constructor.name;
const span = node => ({
  line: node?.location?.startLine() ?? 1,
  column: (node?.location?.startColumn() ?? 0) + 1,
  start: node?.location?.startOffset, bytes: node?.location?.length
});
export class Diagnostic extends Error {
  constructor(message, where={}, code='IR001') {
    super(message);
    this.detail={code,message,...where};
  }
}
function reject(node,message){ throw new Diagnostic(message,span(node)); }
function integer(n,where,op,a,b){
  if(!Number.isInteger(n)||n < -2147483648 || n > 2147483647)
    throw new Diagnostic('Use a signed 32-bit integer. This value needs a wider runtime.',op?{...where,operands:[a,b],op}:where,'IR002');
  return n;
}
export function tree(source){
  if(typeof source!=='string'||new TextEncoder().encode(source).length>16384) throw new Diagnostic('Provide up to 16 KiB of source.');
  if(source.includes('\0') || /^__END__/m.test(source)) throw new Diagnostic('Embedded data requires Ruby.');
  const result=parse(new TextEncoder().encode(source));
  if(result.errors.length) reject(result.errors[0],result.errors[0].message);
  return result.value;
}

function fromPlan(source){
  return source.split(/\r?\n/).map((line,i)=>{
    const s=line.trim();
    if(!s)return '';
    if(/^FUNCTION \w+\(\w+\)$/.test(s))return s.replace('FUNCTION','def');
    if(/^SET \w+ = [\w .()+*<>=!\-]+$/.test(s))return s.slice(4);
    if(/^FOR EACH \w+ IN \w+$/.test(s))return s.replace(/^FOR EACH (\w+) IN (\w+)$/,'$2.each do |$1|');
    if(/^(IF|RETURN) [\w .()+*<>=!\-]+$/.test(s))return s.replace(/^IF/,'if').replace(/^RETURN/,'return');
    if(s==='END')return 'end';
    throw new Diagnostic('Expected FUNCTION, SET, FOR EACH, IF, RETURN or END.',{line:i+1});
  }).join('\n');
}

const ops=['+','-','*','>','<','>=','<=','==','!='];
function identifier(node){
  if(!/^[a-z][a-z0-9_]{0,47}$/.test(node?.name))reject(node,'Use a lower-case identifier of up to 48 characters.');
  return node.name;
}
export function compile(source,language='ruby'){
  if(typeof source!=='string'||new TextEncoder().encode(source).length>16384) throw new Diagnostic('Use up to 16 KiB of source.');
  if(!['ruby','pseudo','up'].includes(language)){
    if(!languages.includes(language))throw new Diagnostic('Unknown source language.');
    return readDialect(source,language,compile,Diagnostic);
  }
  if(language==='up')return parseUp(source,Diagnostic);
  const ruby=language==='pseudo'?fromPlan(source):source;
  const definitions=tree(ruby).statements.body;
  const fn=definitions[0];
  if(definitions.length!==1||kind(fn)!=='DefNode'||fn.receiver)
    reject(fn,'Expected one plain Ruby method. Keep framework declarations in Ruby.');
  function parameter(params){
    if(params?.requireds.length!==1 || params.compactChildNodes().length!==1)reject(params||fn,'Use one required parameter.');
    return identifier(params.requireds[0]);
  }
  const name=identifier(fn), input=parameter(fn.parameters);
  const origins=new Map([[input,span(fn).line]]);
  const locals=new Set();
  let loopVar=null, serial=0;
  const at=node=>({id:++serial,...span(node)});
  const read=node=>{
    if(!locals.has(node.name)&&node.name!==loopVar)reject(node,'Read a scalar after assigning it.');
    return {op:'get',name:node.name,...span(node)};
  };
  function expr(node, depth=0){
    if(depth>20)reject(node,'Split this expression into smaller steps.');
    const loc=span(node);
    if(language==='ruby'&&kind(node)==='StringNode'){
      const text=new TextDecoder().decode(new TextEncoder().encode(source).slice(loc.start,loc.start+loc.bytes));
      const decimal=text.match(/^(["'])(-?(?:0|[1-9]\d*))\1$/);
      const fix=decimal&&Number(decimal[2])>=-2147483648&&Number(decimal[2])<=2147483647?
        {start:loc.start,bytes:loc.bytes,expected:text,replacement:decimal[2]}:undefined;
      throw new Diagnostic('Expected i32, received a Ruby String.',{...loc,origin:loc.line,fix,
        help:fix?'The quotes make '+text+' text. Preview removing them to use it as an integer.':'Use a whole number here. Text needs the Ruby runtime.'},'TYPE');
    }
    if(kind(node)==='IntegerNode')return {op:'int',value:integer(node.value,loc),...loc};
    if(kind(node)==='LocalVariableReadNode')return read(node);
    if(kind(node)==='ParenthesesNode'&&node.body?.body?.length===1)return expr(node.body.body[0],depth+1);
    if(kind(node)==='CallNode'&&!node.block){
      const args=node.arguments_?.arguments_||[];
      if(['length','size','sum'].includes(node.name)&&!args.length&&kind(node.receiver)==='LocalVariableReadNode'&&node.receiver.name===input)
        return {op:node.name==='sum'?'sum':'length',...loc};
      if(ops.slice(0,3).includes(node.name)&&args.length===1)
        return {op:node.name,left:expr(node.receiver,depth+1),right:expr(args[0],depth+1),...loc};
    }
    reject(node,'This operation requires Ruby. Use integer arithmetic, sum or length.');
  }
  function block(nodes,nesting=0){
    if(!nodes?.length||nesting>8)reject(nodes?.[0]||fn,'Use a nonempty block up to eight levels deep.');
    return nodes.map(node=>{
      const loc=at(node);
      switch(kind(node)){
        case 'LocalVariableWriteNode':
        case 'LocalVariableOperatorWriteNode': {
          const key=identifier(node);
          if(key===input||key===loopVar)throw new Diagnostic('Cannot assign to the read-only '+(key===input?'input':'iteration value')+' '+key+'.',
            {...loc,origin:origins.get(key),help:key+' comes from line '+origins.get(key)+'. Store the calculation in a separate local variable.'},'READ_ONLY');
          const declare=!locals.has(key);
          if(declare&&nesting)reject(node,'Initialize this variable before the loop or branch.');
          let value=expr(node.value);
          if(node.binaryOperator){
            if(!ops.slice(0,3).includes(node.binaryOperator))reject(node,'Unsupported update operator.');
            value={op:node.binaryOperator,left:read(node),right:value,...loc};
          }
          locals.add(key);
          return {op:'set',name:key,declare,value,...loc};
        }
        case 'CallNode': {
          const b=node.block;
          if(loopVar||node.name!=='each'||node.arguments_||kind(node.receiver)!=='LocalVariableReadNode'||node.receiver.name!==input||
              kind(b)!=='BlockNode'||kind(b.parameters)!=='BlockParametersNode'||b.parameters.locals.length)
            reject(node,'Only direct iteration over the input array is portable here.');
          const item=parameter(b.parameters.parameters);
          if(item===input||locals.has(item))reject(node,'Use a distinct iteration variable.');
          loopVar=item;
          origins.set(item,loc.line);
          const body=block(b.body?.body,nesting+1);
          loopVar=null;
          return {op:'each',item,body,...loc};
        }
        case 'IfNode': {
          let p=node.predicate;
          while(kind(p)==='ParenthesesNode'&&p.body?.body?.length===1)p=p.body.body[0];
          if(node.subsequent||kind(p)!=='CallNode'||p.block||!ops.slice(3).includes(p.name)||p.arguments_?.arguments_.length!==1)
            reject(node,'Use one integer comparison without an else branch.');
          return {op:'if',test:{op:p.name,left:expr(p.receiver),right:expr(p.arguments_.arguments_[0]),...span(p)},body:block(node.statements?.body,nesting+1),...loc};
        }
        default:reject(node,'This statement needs the Ruby runtime.');
      }
    });
  }
  if(kind(fn.body)!=='StatementsNode'||!fn.body.body.length)reject(fn,'Give the method a body and a final integer result.');
  const nodes=fn.body.body.slice(),last=nodes.pop();
  let value=last;
  if(kind(last)==='ReturnNode'){
    if(last.arguments_?.arguments_?.length!==1)reject(last,'Return a single integer.');
    value=last.arguments_.arguments_[0];
  }
  const body=nodes.length?block(nodes):[];
  body.push({op:'return',...at(last),value:expr(value)});
  if(serial>160)reject(fn,'Split this method into fewer than 160 operations.');
  const ir={version:1,language,source,name,input,signature:'i32[] → i32',body,...span(fn)};
  return language==='ruby'?ir:remapLines(ir,source,language);
}

export function execute(ir,values){
  if(ir.version===2)return runUp(ir,values,Diagnostic);
  if(!Array.isArray(values)||values.length>1024)throw new Diagnostic('Use an array of up to 1,024 integers.');
  for(const n of values)integer(n);
  const env=new Map(), trace=[];
  // v1 forbids input mutation. Cache only after a successful first scan
  // so skipped branches and overflow diagnostics keep evaluation order.
  let result, steps=0, total;
  function evaluate(e){
    if(e.op==='int')return e.value;
    if(e.op==='get')return env.get(e.name);
    if(e.op==='length')return values.length;
    if(e.op==='sum')return total??=values.reduce((s,x)=>integer(s+x,spanOf(e),'+',s,x),0);
    const a=evaluate(e.left),b=evaluate(e.right);
    switch(e.op){
      case '+':return integer(a+b,spanOf(e),e.op,a,b);
      case '-':return integer(a-b,spanOf(e),e.op,a,b);
      case '*':return integer(a*b,spanOf(e),e.op,a,b);
      case '<':return a<b;
      case '>':return a>b;
      case '>=':return a>=b;
      case '<=':return a<=b;
      case '==':return a===b;
      case '!=':return a!==b;
      default:throw new Diagnostic('Unknown operation.');
    }
  }
  const spanOf=e=>({line:e.line,column:e.column});
  function record(node,value){
    if(++steps>20000)throw new Diagnostic('Execution reached the 20,000 step limit.',spanOf(node));
    if(trace.length<512)trace.push({id:node.id,line:node.line,op:node.op,name:node.name||node.item,value,locals:Object.fromEntries(env)});
  }
  function visit(nodes){
    for(const node of nodes){
      if(node.op==='set'){env.set(node.name,evaluate(node.value));record(node,env.get(node.name));}
      if(node.op==='each'){
        for(const n of values){env.set(node.item,n);record(node,n);visit(node.body);}
        env.delete(node.item);
      }
      if(node.op==='if'){const pass=evaluate(node.test);record(node,pass);if(pass)visit(node.body);}
      if(node.op==='return'){result=evaluate(node.value);record(node,result);}
    }
  }
  visit(ir.body);
  return {result,trace,steps,truncated:steps>trace.length};
}
