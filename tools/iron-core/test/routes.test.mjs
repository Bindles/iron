import assert from 'node:assert/strict';
import test from 'node:test';
import {readFile} from 'node:fs/promises';
import {routes,openapi} from '../routes.mjs';
const source=await readFile(new URL('../fixtures/routes.rb',import.meta.url),'utf8');
test('Ruby declarations generate nested GET routes and registered hooks only',()=>{
  assert.match(routes(source),/\/orders\/:order_id\/items/);
  const spec=openapi(source);
  assert.deepEqual(spec.paths['/orders/{order_id}/items'].get.parameters.map(p=>p.name),['order_id','nums']);
  assert.equal(spec.paths['/total'].get.parameters.length,1);
  assert.match(routes(source.replace('orders','books')), /\/books\/:book_id\/items/);
  for(const invalid of [
    source.replace('middleware :trace','middleware :unknown'),
    source.replace('to: :index','to: :create'),
    source.replace('before_action :validate_parent','send(:anything)'),
    source.replace('/total','/orders'),
    source+'\nputs "outside"\n'
  ])assert.throws(()=>routes(invalid),e=>e.detail.code==='ROUTE'&&!!e.detail.line);
});
