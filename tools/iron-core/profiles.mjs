import {createHash} from 'node:crypto';
import {compile,Diagnostic,tree} from './compiler.mjs';
import {emit} from './emit.mjs';

// A retained boundary is a migration decision only. No evaluation or automatic
// invocation of the original program is permitted by this planning API.
export function profile(source,mode='portable'){
  if(!['portable','native','compatible'].includes(mode))throw new Diagnostic('Unknown compilation profile.');
  tree(source); // Malformed Ruby is not a compatible fallback.
  const manifest={version:1,profile:mode,sourceSha256:createHash('sha256').update(source).digest('hex')};
  let ir;
  try{ir=compile(source);}
  catch(error){
    if(mode!=='compatible'||!(error instanceof Diagnostic))throw error;
    return {manifest:{...manifest,outcome:'compatible',runtime:'ruby',contract:'Original Ruby calling convention and exceptions',reason:error.detail,requiresExplicitHandoff:true},retained:source};
  }
  const boundary={...manifest,method:ir.name,contract:{input:'i32[]',maxLength:1024,result:'i32',overflow:'reject'},runtime:mode==='portable'?'iron-ir-v1':'rust',outcome:mode==='portable'?'portable':'native'};
  return mode==='portable'?{manifest:boundary,ir}:{manifest:boundary,...emit(ir,'rust')};
}
