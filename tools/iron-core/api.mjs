import {native} from './native.mjs';
let busy=false;
export async function verifyRequest(req,res){
  const send=(status,payload)=>{
    res.writeHead(status,{'Content-Type':'application/json','Cache-Control':'no-store'});
    res.end(JSON.stringify(payload));
  };
  if(req.method!=='POST'||req.headers.host!=='127.0.0.1:8789'||req.headers.origin!=='http://127.0.0.1:8789'||
      req.headers['content-type']!=='application/json'||req.socket.remoteAddress!=='127.0.0.1')return send(403,{error:'Local editor only.'});
  if(busy)return send(429,{error:'A verification is already running.'});
  busy=true;
  try{
    let body='';
    req.setEncoding('utf8');
    for await(const chunk of req){body+=chunk;if(body.length>36000)return send(413,{error:'Source too large.'});}
    const payload=JSON.parse(body);
    const {source,language,values,action}=payload;
    if(action){
      const {guest}=await import('./guest.mjs');
      return send(200,await guest(payload));
    }
    const [result]=await native(source,language,[values]);
    send(200,{result});
  }catch(error){send(422,{error:error.detail?.message||'Unable to verify this input.',line:error.detail?.line});}
  finally{busy=false;}
}
