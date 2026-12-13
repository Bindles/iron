import {readFile} from 'node:fs/promises';
import {Worker} from 'node:worker_threads';

const wasm=new URL('../../../Codefield-Current/leetcode-extension/node_modules/@ruby/4.0-wasm-wasi/dist/ruby+stdlib.wasm',import.meta.url);
const error=status=>({status,headers:{'content-type':'text/plain'},body:'Ruby fallback unavailable'});
const header=value=>typeof value==='string'&&/^[\x20-\x7e]{0,4096}$/.test(value);
function decode([status,raw,body]){
  if(!Number.isSafeInteger(status)||status<200||status>599||!raw||typeof raw!=='object'||typeof body!=='string')
    throw Error('Invalid Ruby response');
  const headers={};
  for(const name of ['content-type','set-cookie','cache-control']){
    const value=raw[name];
    if(value===undefined)continue;
    if(!(header(value)||name==='set-cookie'&&Array.isArray(value)&&value.length<=8&&value.every(header)))throw Error('Bad header');
    headers[name]=value;
  }
  return {status,headers,body};
}
// One VM per request prevents global Ruby state (including monkey patches)
// from surviving a request. Limits are per adapter instance.
export async function rackFallback(trustedAdapter,{limit=2,timeout=3000}={}){
  if(!Number.isInteger(limit)||limit<1||limit>8||!Number.isInteger(timeout)||timeout<1||timeout>30000)
    throw Error('Invalid worker limits');
  const source=await readFile(trustedAdapter,'utf8');
  const module=await WebAssembly.compile(await readFile(wasm));
  let active=0;
  return async function dispatch({method='GET',path,query='',cookie=''}){
    if(method!=='GET')return error(405);
    if(!header(cookie)||!header(query)||!header(path)||!path.startsWith('/'))return error(400);
    if(active>=limit)return error(503);
    const worker=new Worker(new URL('./rack-worker.mjs',import.meta.url),{
      workerData:{module,source,request:{method,path,query,cookie}},execArgv:[]
    });
    active++;
    let timer;
    try{
      return await new Promise(resolve=>{
        timer=setTimeout(()=>resolve(error(504)),timeout);
        worker.once('message',result=>{
          try{resolve(decode(result));}catch{resolve(error(502));}
        });
        worker.once('error',()=>resolve(error(502)));
        worker.once('exit',()=>resolve(error(502)));
      });
    }finally{
      clearTimeout(timer);
      try{await worker.terminate();}finally{active--;}
    }
  };
}
