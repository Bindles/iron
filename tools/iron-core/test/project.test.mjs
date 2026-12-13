import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdir,writeFile,readFile} from 'node:fs/promises';
import {join} from 'node:path';
import {pack,unpack,renameUnit} from '../project.mjs';
import {temporary} from '../native.mjs';
import {compile} from '../compiler.mjs';
import {emit} from '../emit.mjs';

test('rebuild and undo preserve every original file byte, including opaque assets',()=>temporary(async root=>{
  const original=join(root,'original');
  await mkdir(original);
  const rb='# café keep total\r\ndef total(xs)\r\n  xs.sum\r\nend\r\n';
  const up='# total stays here\nfn total(xs: [i32]) -> i32\n  return sum(xs)\nend\n';
  const files={'one.rb':rb,'two.up':up,'three.plan':emit(compile(rb),'pseudo').code,
    'source.py':emit(compile(rb),'python').code,'image.bin':Buffer.from([255,0,1,252]),
    'utf16.rb':Buffer.from(rb,'utf16le'),'generated.rb':rb,'empty.txt':''};
  for(const [name,data] of Object.entries(files))await writeFile(join(original,name),data);
  const bundle=await pack(original);
  assert.equal(bundle.files.find(f=>f.path==='generated.rb').role,'generated');
  assert.equal(bundle.files.find(f=>f.path==='utf16.rb').role,'opaque');
  const paths=['one.rb','two.up','three.plan'];
  const {edits,updated}=renameUnit(bundle,paths,'total','net');
  assert.equal(edits.length,3);
  const changed=join(root,'changed');
  await unpack(updated,changed);
  for(const [name,value] of Object.entries(files)){
    const expected=paths.includes(name)?value.replace('total(xs','net(xs'):value;
    assert.deepEqual(await readFile(join(changed,name)),Buffer.from(expected));
  }
  const undo=renameUnit(updated,paths,'net','total');
  assert.deepEqual(undo.updated,bundle);
  await unpack(undo.updated,join(root,'restored'));
  await assert.rejects(unpack(bundle,original),/EEXIST/);
  assert.throws(()=>renameUnit(bundle,['generated.rb'],'total','x'));
  assert.throws(()=>renameUnit(bundle,paths,'total','x; end'));
  bundle.files[0].path='../escape';
  await assert.rejects(unpack(bundle,join(root,'bad')),/manifest/);
}));
