import {readFile,writeFile} from 'node:fs/promises';
import {compile} from './compiler.mjs';
import {emit} from './emit.mjs';
import {routes,openapi} from './routes.mjs';
const source=await readFile(new URL('./fixtures/shop/app/services/positive_total.rb',import.meta.url),'utf8');
const target=new URL('../../examples/ruby-endpoint/src/generated.rs',import.meta.url);
const {code}=emit(compile(source),'rust');
const generated='// Generated from positive_total.rb by tools/iron-core/generate.mjs\n#![allow(unused_parens, unused_mut, clippy::all)]\n#[rustfmt::skip]\n'+code;
if(process.argv.includes('--check')){
  if((await readFile(target,'utf8')).replaceAll('\r\n','\n')!==generated)throw Error('Rebuild with npm run generate');
}else await writeFile(target,generated);
const router=new URL('routes.rs',target);
const dsl=await readFile(new URL('fixtures/routes.rb',import.meta.url),'utf8');
const declarations=routes(dsl);
const documentation=new URL('../openapi.json',target);
const spec=JSON.stringify(openapi(dsl),null,2)+'\n';
if(process.argv.includes('--check')){
  if((await readFile(documentation,'utf8')).replaceAll('\r\n','\n')!==spec)throw Error('Rebuild API docs with node generate.mjs');
  if((await readFile(router,'utf8')).replaceAll('\r\n','\n')!==declarations)throw Error('Rebuild routes with node generate.mjs');
}else{
  await writeFile(documentation,spec);
  await writeFile(router,declarations);
}
