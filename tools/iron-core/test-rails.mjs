import {execFileSync} from 'node:child_process';
import {readFileSync,writeFileSync} from 'node:fs';
import assert from 'node:assert/strict';
import * as engine from './compiler.mjs';
import {sanitize,simulate,planRepair} from './web/replay.js';
import {buildRelease} from './release.mjs';

buildRelease('../../target/iron-package');
const results=['html','api'].map(mode=>{
  const raw=execFileSync('ruby',['fixtures/rails/boot.rb',mode],{encoding:'utf8'});
  assert(!raw.includes('private'));
  const result=JSON.parse(raw);
  assert.equal(result.observations.length,7);
  assert.equal(result.writes,7);
  assert.deepEqual(result.ledger.filter(x=>x.event==='shadow').map(x=>x.matches),[1,4,4]);
  return result;
});
const read=path=>readFileSync(path,'utf8').replaceAll('\r','');
const good=engine.compile(read('fixtures/shop/app/services/positive_total.rb'));
const bad=engine.compile(read('fixtures/net.rb'));
const report=results[0],routes=read('fixtures/rails/config/routes.rb').split('\n');
const suite=report.observations.slice(0,3).map((record,i)=>{
  const line=routes.findIndex(s=>s.includes('"'+record.route+'"'))+1;
  assert(line>0);
  const spans=[{label:'GET '+record.route,line,file:'config/routes.rb'},...record.spans].map(s=>{
    const text=read('fixtures/rails/'+s.file).split('\n')[s.line-1].trim();
    assert(text);
    return {...s,text,evidence:s.label.startsWith('GET')?'route declaration':'observed'};
  });
  return {...sanitize(record),spans,id:record.route+'-'+record.status,
    expected:record.status===200?7:null,file:spans.at(-1).file,line:spans.at(-1).line};
});
assert.equal(simulate(engine,good,suite[1]).status,422);
assert.equal(simulate(engine,bad,suite[0]).result,4);
assert.throws(()=>sanitize({...suite[0],route:'https://elsewhere'}));
const card=planRepair(engine,bad,suite,suite[0].id);
assert.deepEqual(card.tests,['/total-200','/total-422']);
assert.equal(card.verify(bad).closed,false);
assert.equal(card.verify(good).closed,true);
const orders=JSON.parse(execFileSync('ruby',['fixtures/orders/boot.rb'],{encoding:'utf8'}));
assert.deepEqual([orders.posts,orders.inserts,orders.reads],[5,3,3]);
const out={orders,modes:results.map(({mode,writes,observations})=>({mode,writes,requests:observations.length})),
  rails:report.rails,ruby:report.ruby,sqlite:report.sqlite,ledger:report.ledger,suite};
if(process.argv.includes('--record'))writeFileSync('rails-results.json',JSON.stringify(out,null,2)+'\n');
else assert.deepEqual(out,JSON.parse(read('rails-results.json')));
console.log(out.modes,card.tests,'verified offline repair');
