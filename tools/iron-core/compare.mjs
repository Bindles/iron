import {compile,execute} from './compiler.mjs';
import {createHash} from 'node:crypto';
// Breadth-first enumeration finds a shortest input witness, even with empty arrays.
export function compare(left,right,{bound=2,length=4}={}){
  if(!Number.isInteger(bound)||!Number.isInteger(length)||bound<0||bound>10||length<0||length>8||
     Array.from({length:length+1},(_,i)=>(2*bound+1)**i).reduce((a,b)=>a+b,0)>20000)throw Error('Choose a smaller finite domain.');
  const pair=[left,right].map(p=>compile(p.source,p.language));
  const certificate={kind:'Iron finite-domain result check v1',bound,length,
    hashes:pair.map(p=>createHash('sha256').update(p.language+'\0'+p.source).digest('hex')),checked:0};
  const queue=[[]];
  for(const values of queue){
    const [a,b]=pair.map(ir=>execute(ir,values));
    certificate.checked++;
    if(a.result!==b.result){
      const i=a.trace.findIndex((e,j)=>e.value!==b.trace[j]?.value||e.op!==b.trace[j]?.op);
      return {...certificate,equal:false,witness:{values,left:a.result,right:b.result,
        firstDifferentEvent:i<0?null:{step:i+1,left:a.trace[i],right:b.trace[i]}}};
    }
    if(values.length<length)for(let x=-bound;x<=bound;x++)queue.push([...values,x]);
  }
  return {...certificate,equal:true};
}
