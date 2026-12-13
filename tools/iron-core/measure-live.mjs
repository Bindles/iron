// Dedicated development guest only. Refuse to replace other revisions.
import {readFile,writeFile} from 'node:fs/promises';
import {performance} from 'node:perf_hooks';
import {setTimeout as delay} from 'node:timers/promises';
import {temporary,command} from './native.mjs';
import {join} from 'node:path';
import {createHash} from 'node:crypto';
import {fileURLToPath} from 'node:url';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {generateGuest,replaceGuest} from './guest.mjs';
const guest=new URL('../../examples/hot-reload/ruby-guest/src/generated.rs',import.meta.url);
const runner=fileURLToPath(new URL('./live.mjs',import.meta.url));
const initial=await readFile(guest,'utf8');
const source=await readFile('fixtures/shop/app/services/positive_total.rb','utf8');
const read=async()=>{const r=await fetch('http://127.0.0.1:8792/total?nums=%5B2,-3,5%5D',{signal:AbortSignal.timeout(2000)});if(!r.ok)throw Error('HTTP '+r.status);return r.json();};
const baseline=generateGuest(source,'ruby');
let current=initial;
if((await read()).revision!==baseline.hash||initial.replaceAll('\r\n','\n')!==baseline.output)throw Error('Start with the clean positive-total demo.');
// Sample the listener's working set, excluding Cargo, rustc and the probe client.
if(process.platform!=='win32')throw Error('The working set sampler requires Windows.');
const sampler=spawn('powershell.exe',['-NoProfile','-NonInteractive','-Command',`
  $ErrorActionPreference='Stop'
  $listener=Get-NetTCPConnection -State Listen -LocalPort 8792 -LocalAddress '127.0.0.1'
  $server=Get-Process -Id $listener.OwningProcess
  if($server.ProcessName -ne 'hotreload-demo-host'){throw 'Unexpected listener'}
  while(!$server.HasExited){$server.Refresh();$server.WorkingSet64;Start-Sleep -Milliseconds 100}
`],{windowsHide:true,stdio:['ignore','pipe','inherit']});
let rss='';
sampler.stdout.on('data',b=>rss+=b);
const ended=once(sampler,'exit');
await Promise.race([once(sampler.stdout,'data'),ended]);
if(!rss.trim())throw Error('Server memory sampling failed.');
const samples=[],errors=[],known=new Map([[baseline.hash,7]]);
let running=true,requests=0,bad=0,peakProcessRss=0;
const monitor=Promise.all(Array.from({length:4},async()=>{while(running){
  try{requests++;const v=await read();if(!known.has(v.revision)||known.get(v.revision)!==v.result)bad++;}
  catch{bad++;}
  peakProcessRss=Math.max(peakProcessRss,process.memoryUsage.rss());
  await delay(40);
}}));
await temporary(async dir=>{
  async function change(s,n){
    const before=await readFile(guest,'utf8');
    if(before!==current)throw Error('Concurrent guest change. Stopping.');
    const {hash:target,output}=generateGuest(s,'ruby'),path=join(dir,'demo.rb');
    known.set(target,n);
    const start=performance.now();
    await writeFile(path,s);
    await command(dir,process.execPath,[runner,path],30000,{IRON_EXPECTED_GUEST:createHash('sha256').update(current).digest('hex')});
    const staged=performance.now();
    current=output;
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
  finally{
    try{
      if(current!==initial)await change(source,7);
      await replaceGuest(initial,current);
    }catch(e){errors.push('Restore: '+e.message);}
    running=false;await monitor;
    if(sampler.exitCode!==null)errors.push('Server sampler stopped early');
    sampler.kill();await ended;
  }
});
const memory=rss.trim().split(/\s+/).map(Number).filter(n=>n>0);
const percentile=(key,p)=>samples.map(s=>s[key]).sort((a,b)=>a-b)[Math.ceil(samples.length*p)-1];
const report={platform:process.platform,completed:samples.length,errors,requests,bad,peakMonitorRssBytes:peakProcessRss,
  clients:4,serverWorkingSetBytes:{first:memory[0],peak:Math.max(...memory),last:memory.at(-1),samples:memory.length},
  stageMs:[percentile('stage',.5),percentile('stage',.95)],totalMs:[percentile('total',.5),percentile('total',.95)],samples};
await writeFile(errors.length||bad?'live-failure.json':'live-results.json',JSON.stringify(report,null,2)+'\n');
console.log({...report,samples:undefined});
if(errors.length||bad)process.exitCode=1;
