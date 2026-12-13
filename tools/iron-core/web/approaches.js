// Both approaches choose the earliest finishing pair, then the earliest start.
// The same operation stream drives lesson traces and aggregate work counts.
export const approaches={
  pairs:{
    hint:'Visit each earlier index. Two nested loops can revisit the same number many times.',
    ruby:'def pair(xs, target)\n  xs.each_index do |j|\n    j.times do |i|\n      return [i,j] if xs[i]+xs[j] == target\n    end\n  end\n  nil\nend',
    python:'def pair(xs, target):\n    for j in range(len(xs)):\n        for i in range(j):\n            if xs[i]+xs[j] == target:\n                return [i,j]\n    return None'
  },
  index:{
    hint:'Look up the complement before storing this value. Keep the earliest index for duplicates.',
    ruby:'def pair(xs, target)\n  seen = {}\n  xs.each_with_index do |x,j|\n    i = seen[target-x]\n    return [i,j] if i\n    seen[x] ||= j\n  end\n  nil\nend',
    python:'def pair(xs, target):\n    seen = {}\n    for j,x in enumerate(xs):\n        if target-x in seen:\n            return [seen[target-x],j]\n        seen.setdefault(x,j)\n    return None'
  }
};
export const corpus=[[[2,7,11,15],9,[0,1]],[[3,3],6,[0,1]],[[3],6,null],[[-4,8,2],4,[0,1]],[[],0,null]];
export const held=[[[1,1,4],5,[0,2]],[[0,0],0,[0,1]],[[5,2,7,4],9,[1,2]],[[-7,2,1],88,null]];
function observe(target,op,i,j,hit){
  if(Array.isArray(target))target.push({op,i,j,hit});
  else{target.first??=op;target.cost++;}
}
export function solvePair(kind,xs,target,trace,broken=false){
  const seen=new Map();
  for(let j=0;j<xs.length;j++){
    const x=xs[j];
    if(kind==='pairs'){
      for(let i=0;i<j;i++){
        const hit=xs[i]+x===target;
        if(trace)observe(trace,'compare',i,j,hit);
        if(hit)return [i,j];
      }
    }else if(kind==='index'){
      if(broken)seen.set(x,j);
      const i=seen.get(target-x);
      if(trace)observe(trace,'lookup',i,j,i!==undefined);
      if(i!==undefined)return [i,j];
      if(!seen.has(x))seen.set(x,j);
    }else throw Error('Unknown method');
  }
  return null;
}
const equal=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
export function assess(kind,cases=corpus,broken=false){
  const events=[];
  const results=cases.map(([xs,t,want])=>{
    const trace=[],result=solvePair(kind,xs,t,trace,broken);
    events.push(...trace);
    return {xs,t,want,trace,result,passed:equal(result,want)};
  });
  const detected=events.some(e=>e.op==='lookup')?'index':events.some(e=>e.op==='compare')?'pairs':null;
  return {detected,results,pass:results.every(r=>r.passed)};
}
export function exercise(){
  const failure=assess('index',corpus,true).results.find(r=>!r.passed);
  const fixed=[];
  solvePair('index',failure.xs,failure.t,fixed);
  const first=failure.trace.findIndex((e,i)=>!equal(e,fixed[i]));
  return {failure,fixed,first};
}
export function profilePair(kind){
  const input=Array.from({length:640},(_,i)=>i-300),trace={cost:0};
  solvePair(kind,input,900,trace);
  const {cost,first}=trace;
  let sink=0;
  const times=[];
  for(let i=0;i<14;i++){
    const start=performance.now();
    for(let k=0;k<12;k++)sink+=solvePair(kind,input,900-k)?.[0]??1;
    if(i>2)times.push((performance.now()-start)/12);
  }
  times.sort((a,b)=>a-b);
  return {kind,cost,first,median:times[5],sink,valid:assess(kind).pass&&assess(kind,held).pass};
}
export function recommend(current,candidate){
  if(!candidate.valid||candidate.sink!==current.sink)return 'reject mismatch';
  return candidate.median<current.median&&candidate.cost<current.cost?'accept':'reject slowdown';
}
