import {parseUp} from './up.mjs';
import {runUp} from './up-runtime.mjs';
import {emit,rustApp} from './generate.mjs';

export {parseUp,UpError} from './up.mjs';
export {runUp} from './up-runtime.mjs';
export function run(source,args){
  return runUp(parseUp(source),args);
}
export function translate(source,target='rust'){
  const program=parseUp(source);
  if(target==='app')return rustApp(emit(program,'rust').code);
  return emit(program,target).code;
}
