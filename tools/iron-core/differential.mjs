import {compile,execute} from './compiler.mjs';

export function vectors(seed=531,count=30){
  if(!Number.isInteger(seed)||seed<1||seed>=2147483647||!Number.isInteger(count)||count<1||count>5000)
    throw RangeError('Invalid seed or vector count.');
  return Array.from({length:count},(_,i)=>Array.from({length:i%11},()=>((seed=seed*16807%2147483647)%101)-50));
}

// Reduce a failing input to a fixed point under deletion and magnitude
// simplification. Keep both programs and the failure class unchanged.
export async function minimize(values,fails){
  let best=values.slice(),checks=0;
  const check=async xs=>{checks++;return fails(xs);};
  if(!await check(best))throw Error('The initial input does not reproduce the mismatch.');
  again:while(true){
    for(let size=best.length;size;size=Math.floor(size/2)){
      for(let i=0;i+size<=best.length;i++){
        const xs=best.toSpliced(i,size);
        if(await check(xs)){best=xs;continue again;}
      }
    }
    for(const [i,n] of best.entries()){
      for(const v of new Set([0,Math.sign(n),Math.trunc(n/2)])){
        if(Math.abs(v)>=Math.abs(n))continue;
        const xs=best.with(i,v);
        if(await check(xs)){best=xs;continue again;}
      }
    }
    return {values:best,checks};
  }
}
export async function differential(left,right,seed=531,count=30){
  const pair=[left,right].map(p=>compile(p.source,p.language));
  const results=xs=>pair.map(ir=>execute(ir,xs).result);
  const differs=xs=>{const [a,b]=results(xs);return a!==b;};
  const cases=vectors(seed,count);
  for(const [index,input] of cases.entries()){
    if(!differs(input))continue;
    const reduced=await minimize(input,differs);
    return {seed,tested:index+1,input,original:results(input),...reduced,results:results(reduced.values)};
  }
  return {seed,tested:count,mismatch:false};
}
