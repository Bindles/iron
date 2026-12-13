// Cold process, cached Cargo artifacts. The existing warm host stays on 8792.
import {spawn} from 'node:child_process';
import {createServer} from 'node:net';
import {once} from 'node:events';
import {fileURLToPath} from 'node:url';
import {setTimeout as wait} from 'node:timers/promises';
import {writeFile} from 'node:fs/promises';

const exe=fileURLToPath(new URL('../../target/debug/hotreload-demo-host'+(process.platform==='win32'?'.exe':''),import.meta.url));
const port=18792;
const url=p=>'http://127.0.0.1:'+p+'/total?nums=%5B2,-3,5%5D';
const reference=await (await fetch(url(8792))).json();
if(reference.result!==7||!reference.revision)throw Error('Check the dedicated guest first.');
const samples=[],errors=[];
async function cold(){
  const reservation=createServer().listen(port,'127.0.0.1');
  await once(reservation,'listening');
  await new Promise(resolve=>reservation.close(resolve));
  const start=performance.now();
  const host=spawn(exe,['--ruby'],{windowsHide:true,env:{...process.env,PORT:String(port)}});
  const exit=once(host,'exit');
  let log='';
  for(const stream of [host.stdout,host.stderr])stream.on('data',buf=>{log=(log+buf).slice(-2048);});
  try{
    while(!log.includes('Listening on http://127.0.0.1:'+port)){
      if(host.exitCode!==null||performance.now()-start>30000)throw Error('Host startup failed. '+log);
      await wait(5);
    }
    const res=await fetch(url(port),{signal:AbortSignal.timeout(2000),headers:{Connection:'close'}});
    const body=await res.json();
    if(!res.ok||body.revision!==reference.revision||body.result!==7)throw Error('Unexpected response');
    return Math.round(performance.now()-start);
  }finally{host.kill();await exit;}
}
for(let i=0;i<100;i++){
  try{samples.push(await cold());}catch(e){errors.push({attempt:i+1,error:e.message});break;}
}
const ordered=[...samples].sort((a,b)=>a-b);
const report={platform:process.platform,revision:reference.revision,mode:'fresh debug process to first matching HTTP response, cached Cargo target',completed:samples.length,errors,hostMs:[ordered[49],ordered[94]],samples};
console.log({...report,samples:undefined});
await writeFile(errors.length?'cold-failure.json':'cold-results.json',JSON.stringify(report,null,2)+'\n');
if(errors.length)process.exitCode=1;
