// Loopback-only native checks for the browser showcase. Never invoke the
// original source or pass it to the shell. Compile checked Rust lowering only.
import {createServer} from 'node:http';
import {once} from 'node:events';
import {readFile,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {nativeSession,command,temporary,rustDiagnostic} from './native.mjs';
import {lockProgram} from './portable.mjs';
import {execute} from './compiler.mjs';

export async function probe(detail){
  const {op,operands}=detail;
  if(!['+','-','*'].includes(op)||operands?.length!==2||
    operands.some(n=>!Number.isInteger(n)||n< -2147483648||n>2147483647))throw Error('Unknown operands');
  return temporary(async dir=>{
    const source='const RESULT: i32 = ('+operands[0]+'i32) '+op+' ('+operands[1]+'i32);';
    await writeFile(join(dir,'main.rs'),source);
    try{await command(dir,'rustc',['--crate-type=lib','--error-format=json','main.rs']);}
    catch(e){
      const diagnostic=rustDiagnostic(e.stderr,[{source:detail.line}]).detail;
      if(diagnostic.rustCode==='E0080')return {...diagnostic,source};
      throw e;
    }
    throw Error('Unexpectedly valid expression');
  });
}

export async function servePreview(task,port=8793){
  return nativeSession(async check=>{
    let busy=false;
    const server=createServer(async(req,res)=>{
      const host='127.0.0.1:'+server.address().port;
      const send=(status,data,type='application/json')=>{
        res.writeHead(status,{'Content-Type':type,'Cache-Control':'no-store','X-Content-Type-Options':'nosniff'});
        res.end(type==='application/json'&&!Buffer.isBuffer(data)?JSON.stringify(data):data);
      };
      if(req.headers.host!==host||req.socket.remoteAddress!=='127.0.0.1')return send(403,{});
      if(req.method==='GET'){
        const file=req.url.split('?')[0].slice(1)||'index.html';
        if(!/^[a-z-]+\.(html|css|js|json|wasm|tgz)$/.test(file))return send(404,{});
        const types={html:'text/html',js:'text/javascript',json:'application/json',css:'text/css',wasm:'application/wasm',tgz:'application/gzip'};
        try{return send(200,await readFile(new URL('../../site/public/iron-core/'+file,import.meta.url)),types[file.split('.').at(-1)]);}
        catch{return send(404,{});}
      }
      if(req.method!=='POST'||req.url!=='/check'||req.headers.origin!=='http://'+host||
        req.headers['content-type']!=='application/json')return send(403,{});
      if(busy)return send(429,{error:'Compiler occupied'});
      busy=true;
      try{
        let body='';
        req.setEncoding('utf8');req.setTimeout(5000,()=>req.destroy());
        for await(const part of req){body+=part;if(body.length>48000)return send(413,{});}
        const {source,language,values}=JSON.parse(body);
        if(typeof language!=='string')return send(400,{});
        const {ir,up}=lockProgram(source,language);
        try{execute(ir,values);}
        catch(e){
          if(e.detail?.operands)return send(422,{diagnostic:await probe(e.detail)});
          throw e;
        }
        const run=await check(up.code,'up',[values]);
        send(200,{result:run.actual[0],cached:run.cached,ms:run.buildMs+run.runMs});
      }catch(e){send(422,{error:e.detail?.message||'Unable to verify input.',diagnostic:e.detail});}
      finally{busy=false;}
    });
    server.listen(port,'127.0.0.1');await once(server,'listening');
    try{return await task('http://127.0.0.1:'+server.address().port);}
    finally{server.close();server.closeAllConnections();}
  });
}
if(import.meta.main)await servePreview(async url=>{
  console.log('Open '+url+'/#showcase for live native checks.');
  await Promise.race(['SIGINT','SIGTERM'].map(sig=>once(process,sig)));
});
