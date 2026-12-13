import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
async function request(action,base,source){
  const response=await fetch('http://127.0.0.1:8789/api/iron/verify',{method:'POST',headers:{origin:'http://127.0.0.1:8789','content-type':'application/json'},body:JSON.stringify({action,base,source,language:'up',values:[2,-3,5]})});
  const data=await response.json();
  if(data.error)throw Error(data.error);
  return data;
}
const original=await request('status');
assert.equal(original.result,7);
const net='fn net(nums: [i32]) -> i32\n  return sum(nums)\nend';
const changed=await request('apply',original.serving,net);
try{
  assert.equal(changed.result,4);
  assert.equal(changed.serving,changed.staged);
  assert.equal(changed.previous,original.serving);
  await assert.rejects(request('apply',original.serving,net),/stale/);
  await assert.rejects(request('apply',changed.serving,'bad syntax'),/Start with/);
  assert.equal((await request('status')).result,4);
}finally{
  const undo=await request('undo',changed.serving);
  assert.equal(undo.serving,original.serving);
  assert.equal(undo.rolledBack,true);
}
assert.equal((await request('apply',original.serving,await readFile('fixtures/positive.up','utf8'))).unchanged,true);
console.log('UP staged, served, stale and invalid edits refused, rollback verified',original.serving,changed.serving);
