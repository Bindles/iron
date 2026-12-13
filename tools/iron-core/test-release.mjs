import {buildRelease,binary,verifyRelease} from './release.mjs';
import {mkdirSync,mkdtempSync,readFileSync,appendFileSync,readdirSync} from 'node:fs';
import {resolve,join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {once} from 'node:events';
import {execFileSync,spawnSync} from 'node:child_process';
import {chromium} from 'playwright-core';
import assert from 'node:assert/strict';

const root=resolve('../../target');
mkdirSync(root,{recursive:true});
const dir=mkdtempSync(join(root,'release-')),second=mkdtempSync(join(root,'rebuild-'));
const manifest=buildRelease(dir);
await new Promise(resolve=>setTimeout(resolve,1500));
const other=buildRelease(second);
assert.deepEqual(other,manifest);
appendFileSync(join(second,binary),'!');
assert.throws(()=>verifyRelease(second,manifest),/Digest mismatch/);
assert.throws(()=>verifyRelease(dir,{...manifest,pins:{version:'2'}}),/provenance/);
const loadFile=name=>import(pathToFileURL(join(dir,name)));
const solve=await (await loadFile('iron_total.mjs')).load(readFileSync(join(dir,'iron_total.wasm')));
const run=(cmd,...args)=>execFileSync(cmd,args,{cwd:dir,encoding:'utf8'}).trim();
const gem=run('ruby','-rrbconfig','-e','puts File.join(RbConfig::CONFIG["bindir"], "gem")');
run('ruby',gem,'build','iron_total.gemspec');
run('ruby',gem,'install','--local','--no-document','--ignore-dependencies','--install-dir',join(dir,'local'),readdirSync(dir).find(s=>s.endsWith('.gem')));
const ruby=run('ruby','-e',`Gem.use_paths(File.expand_path('local'),Gem.path)
gem 'iron_total','= 0.1.0'
require 'iron_total'
require 'json'
puts JSON.generate([[2,-3,5],[],[true],[2147483647,1]].map do |xs|
  IronTotal.solve(xs)
rescue ArgumentError,RangeError => e
  e.message
end)`);
const python=run('python','-c',`from iron_total import solve
import json
def call(xs):
    try: return solve(xs)
    except (ValueError,OverflowError) as err: return str(err)
print(json.dumps(list(map(call,[[2,-3,5],[],[True],[2147483647,1]]))))`);
const expected=[7,0,'invalid','overflow'];
for(const value of [ruby,python])assert.deepEqual(JSON.parse(value),expected);
const server=(await loadFile('http.mjs')).service();
server.listen(0,'127.0.0.1');
await once(server,'listening');
const browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL||'msedge'});
try{
  const url='http://127.0.0.1:'+server.address().port;
  const page=await browser.newPage({viewport:{width:375,height:760},isMobile:true,hasTouch:true});
  await page.goto(url);
  for(const [i,xs] of [[2,-3,5],[],[true],[2147483647,1]].entries()){
    const want=expected[i],valid=i<2;
    if(valid)assert.equal(solve(xs),want);
    else assert.throws(()=>solve(xs),new RegExp(want));
    const child=spawnSync(join(dir,binary),xs.map(String),{encoding:'utf8'});
    assert.equal(child.status,valid?0:2);
    if(valid)assert.equal(+child.stdout,want);
    const response=await fetch(url+'/solve',{method:'POST',body:JSON.stringify(xs)});
    assert.equal(response.status,valid?200:400);
    assert.deepEqual(await response.json(),valid?{result:want}:{error:want});
    await page.fill('input',JSON.stringify(xs));await page.tap('button');
    assert.equal(await page.innerText('output'),String(want));
  }
  console.log('CLI, RubyGem, Python, JS/WASM, HTTP and mobile web passed. Two independent builds matched.',manifest.artifacts);
}finally{await browser.close();server.close();}
