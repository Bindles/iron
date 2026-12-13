import {WASI} from '@bjorn3/browser_wasi_shim';
import {parsePrism} from './node_modules/@ruby/prism/src/parsePrism.js';
export async function loadPrism(){
  const bytes=await (await fetch(new URL('./prism.wasm',import.meta.url))).arrayBuffer();
  const wasi=new WASI([],[],[]);
  const {instance}=await WebAssembly.instantiate(bytes,{wasi_snapshot_preview1:wasi.wasiImport});
  wasi.initialize(instance);
  return source=>parsePrism(instance.exports,source);
}
