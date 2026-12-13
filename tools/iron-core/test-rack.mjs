// Run explicitly with the trusted fixture. No imported Rails project is booted.
import {createServer} from 'node:http';
import {once} from 'node:events';
import assert from 'node:assert/strict';
import {rackFallback} from './rack.mjs';
import {profile} from './profiles.mjs';
import {readFile} from 'node:fs/promises';

const fixture=new URL('fixtures/fallback.rb',import.meta.url);
assert.equal(profile(await readFile(fixture,'utf8'),'compatible').manifest.runtime,'ruby');
const fallback=await rackFallback(fixture,{limit:1,timeout:3500});
const server=createServer(async(req,res)=>{
  const [path,query]=req.url.split('?');
  const response=path==='/health'?{status:200,headers:{},body:'ok'}:
    await fallback({method:req.method,path,query,cookie:req.headers.cookie});
  res.writeHead(response.status,response.headers);
  res.end(response.body);
});
server.listen(0,'127.0.0.1');
await once(server,'listening');
try{
  const root='http://127.0.0.1:'+server.address().port;
  const request=(path,opts)=>fetch(root+path,opts);
  const cookie='id=example; name=test';
  const legacy=await request('/legacy?order=42',{headers:{cookie}});
  assert.equal(legacy.status,200);
  assert.deepEqual(legacy.headers.getSetCookie(),['sample=1; Path=/','theme=blue; Path=/']);
  assert.deepEqual(await legacy.json(),[cookie,'order=42']);
  assert.equal((await request('/missing')).status,404);
  assert.equal((await request('/legacy',{method:'POST'})).status,405);
  const failed=await request('/fail');
  assert.equal(failed.status,502);assert.doesNotMatch(await failed.text(),/private/);
  const expected={version:'4.0.0',shared:true,cyclic:true,lazy:[[],2,[1,'before','after']],dispatched:12,
    exception:'KeyError',unicode:['UTF-8',4,5],large:String(2n**80n+1n),set_size:2,missing:null,recursive:14};
  for(const path of ['/observe','/patch','/observe']){
    const observed=await (await request(path)).json();
    assert.deepEqual(observed,{...expected,dispatched:path==='/patch'?7:12});
  }
  const busy=fallback({path:'/slow'});
  assert.equal((await request('/legacy')).status,503);
  assert.equal(await (await request('/health')).text(),'ok');
  assert.equal((await busy).status,504);
  assert.equal((await request('/legacy')).status,200);
  console.log('Ruby 4.0 WASM · cookies, exception isolation, concurrency, timeout, recovery, cycles, aliases, lazy effects, patch isolation 12 → 7 → 12');
}finally{server.close();}
