// Dedicated development guest only. Refuse to replace other revisions.
import {readFile,writeFile} from 'node:fs/promises';
import {performance} from 'node:perf_hooks';
import {setTimeout as delay} from 'node:timers/promises';
import {temporary,command} from './native.mjs';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {compile} from './compiler.mjs';
import {emit} from './emit.mjs';
import {fileURLToPath} from 'node:url';
const guest=new URL('../../examples/hot-reload/ruby-guest/src/generated.rs',import.meta.url);
const runner=fileURLToPath(new URL('./live.mjs',import.meta.url));
const initial=await readFile(guest,'utf8');
const hash=s=>createHash('sha256').update(emit(compile(s),'rust').code).digest('hex').slice(0,12);
const source=await readFile('fixtures/shop/app/services/positive_total.rb','utf8');
const read=async()=>{const r=await fetch('http://127.0.0.1:8792/total?nums=%5B2,-3,5%5D',{signal:AbortSignal.timeout(2000)});if(!r.ok)throw Error('HTTP '+r.status);return r.json();};
let current=hash(source);
if((await read()).revision!==current||!initial.includes('"'+current+'"'))throw Error('Start with the clean positive-total demo.');
const samples=[],errors=[],known=new Map([[current,7]]);
let running=true,requests=0,bad=0,peakProcessRss=0;
const monitor=(async()=>{while(running){
  try{requests++;const v=await read();if(known.get(v.revision)!==v.result)bad++;}
  catch{bad++;}
  peakProcessRss=Math.max(peakProcessRss,process.memoryUsage.rss());
  await delay(40);
}})();
await temporary(async dir=>{
  async function change(s,n){
    if(!(await readFile(guest,'utf8')).includes('"'+current+'"'))throw Error('Concurrent guest change. Stopping.');
    const target=hash(s),path=join(dir,'demo.rb');
    known.set(target,n);
    const start=performance.now();
    await writeFile(path,s);
    await command(dir,process.execPath,[runner,path]);
    const staged=performance.now();
    current=target;
    while(performance.now()-start<15000){
      const v=await read();
      if(v.revision===target&&v.result===n)return {stage:Math.round(staged-start),total:Math.round(performance.now()-start)};
      await delay(25);
    }
    throw Error('Reload timeout');
  }
  try{
    for(let i=1;i<=100;i++){
      const t=await change(source.replace('total = 0','total = '+i),7+i);
      samples.push(t);
      if(i%20===0)console.log(i,t);
    }
  }catch(e){errors.push(e.message.split('\n')[0]);}
  finally{running=false;await monitor;await change(source,7);}
});
const percentile=(key,p)=>samples.map(s=>s[key]).sort((a,b)=>a-b)[Math.ceil(samples.length*p)-1];
const report={platform:process.platform,completed:samples.length,errors,requests,bad,peakMonitorRssBytes:peakProcessRss,
  stageMs:[percentile('stage',.5),percentile('stage',.95)],totalMs:[percentile('total',.5),percentile('total',.95)],samples};
if(samples.length===100)await writeFile('live-results.json',JSON.stringify(report,null,2)+'\n');
console.log({...report,samples:undefined});
if(errors.length||bad)process.exitCode=1;
