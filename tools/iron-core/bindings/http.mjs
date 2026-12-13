import {load} from './iron_total.mjs';
import {readFile} from 'node:fs/promises';
import {createServer} from 'node:http';

const solve=await load(await readFile(new URL('./iron_total.wasm',import.meta.url)));
export function service(){
  return createServer(async(req,res)=>{
    if(req.url==='/'||['/iron_total.mjs','/iron_total.wasm'].includes(req.url)){
      const file=req.url==='/'?'index.html':req.url.slice(1);
      const type=file.endsWith('wasm')?'application/wasm':file.endsWith('mjs')?'text/javascript':'text/html';
      return res.writeHead(200,{'content-type':type}).end(await readFile(new URL(file,import.meta.url)));
    }
    if(req.method!=='POST'||req.url!=='/solve')return res.writeHead(404).end();
    res.setHeader('content-type','application/json');
    try{
      let body='';
      req.setEncoding('utf8');
      for await(const part of req){
        body+=part;
        if(body.length>16384)return res.writeHead(413).end();
      }
      res.end(JSON.stringify({result:solve(JSON.parse(body))}));
    }catch(e){res.writeHead(400).end(JSON.stringify({error:e instanceof RangeError?'overflow':'invalid'}));}
  });
}
