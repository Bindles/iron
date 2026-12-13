import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {setTimeout as delay} from 'node:timers/promises';
const get=async()=> (await fetch('http://127.0.0.1:8792/total?nums=%5B2,-3,5%5D')).json();
const stage=path=>execFileSync(process.execPath,['live.mjs',path],{stdio:'pipe'});
async function wait(n){
  for(let i=0;i<120;i++){
    const value=await get();
    if(value.result===n)return value;
    await delay(250);
  }
  throw Error('Generation did not change');
}
const original=await wait(7);
try{
  stage('fixtures/net.rb');
  const changed=await wait(4);
  assert.notEqual(original.revision,changed.revision);
  assert.throws(()=>stage('fixtures/dynamic.rb'));
  assert.deepEqual(await get(),changed);
  console.log('Swapped',original,changed,'and retained on refusal');
}finally{
  stage('fixtures/shop/app/services/positive_total.rb');
  assert.deepEqual(await wait(7),original);
  console.log('Restored initial revision');
}
