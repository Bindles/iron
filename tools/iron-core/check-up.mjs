import {temporary,command} from './native.mjs';
import {readFile,writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import assert from 'node:assert/strict';

const archive=await readFile(new URL('../../site/public/iron-core/up.tgz',import.meta.url));
if(process.argv[2]){
  const response=await fetch(process.argv[2]);
  assert.equal(response.status,200);
  const bytes=Buffer.from(await response.arrayBuffer());
  assert(bytes.equals(archive),'Published UP package differs from the local archive');
}
await temporary(async dir=>{
  await writeFile(join(dir,'up.tgz'),archive);
  await command(dir,'tar',['-xzf','up.tgz']);
  const root=join(dir,'package');
  const up=(...args)=>command(root,process.execPath,['cli.mjs',...args]);
  const example='examples/positive.up';
  assert.equal(await up('run',example,'[[2,-3,5]]'),'7');
  assert.equal(await up('run','examples/graph.up','[[2,-3,5],"café🌏"]'),'10');
  assert.equal(JSON.parse(await up('test','examples/modules.json','examples/modules.lock')).passed,2);
  const bin=process.platform==='win32'?'score.exe':'score';
  await up('build',example,bin);
  assert.equal(await command(root,join(root,bin),['2','-3','5']),'7');
  await assert.rejects(up('build',example,bin),/EEXIST/);
  console.log(archive.length,'bytes · isolated archive · interpreter, graph, modules, native output and overwrite protection passed');
});
