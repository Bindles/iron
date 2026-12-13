import {dialects,emitDialect} from './dialects.mjs';
import {emit as emitCommon} from '../../up/generate.mjs';

export function emit(ir,target){
  if(ir.version===1&&Object.hasOwn(dialects,target))return emitDialect(ir,target);
  return emitCommon(ir,target);
}
