import {chromium} from 'playwright-core';
import {createServer} from 'node:http';
import {readFile} from 'node:fs/promises';
import {once} from 'node:events';
import {join} from 'node:path';
import assert from 'node:assert/strict';
import {languages} from './dialects.mjs';

const server=createServer(async(req,res)=>{
  const name=req.url.split('?')[0].slice(1)||'index.html';
  if(!/^[\w.-]+$/.test(name)){res.writeHead(400).end();return;}
  try{
    const body=await readFile(new URL('../../site/public/iron-core/'+name,import.meta.url));
    const type={html:'text/html',js:'text/javascript',css:'text/css',wasm:'application/wasm',json:'application/json'}[name.split('.').at(-1)];
    res.writeHead(200,{'Content-Type':type});res.end(body);
  }catch{res.writeHead(404).end();}
});
server.listen(0,'127.0.0.1');
await once(server,'listening');
const browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL||'msedge'});
try{
  const page=await browser.newPage({viewport:{width:1480,height:960}});
  const errors=[];
  page.on('pageerror',e=>errors.push(e.message));
  page.setDefaultTimeout(6000);
  await page.goto((process.argv[2]||'http://127.0.0.1:'+server.address().port+'/')+'#demo');
  await page.locator('#result').filter({hasText:'Interpreted → 7'}).waitFor();
  const source=page.locator('textarea');
  const original='# café\n'+(await source.inputValue()).replace('if n > 0','if n > 0 # filter');
  await source.fill(original);
  await page.locator('#bars button').nth(3).hover();
  assert.match(await page.innerText('#explore'),/0 → 2/);
  assert.match(await page.innerText('#explore'),/checked_add/);
  await page.click('#bars .skip');
  await page.click('#pin');
  const event=(await page.innerText('#code')).split('    ')[0];
  for(const lang of [...languages.slice(1),'pseudo','up','ruby']){
    await page.selectOption('#lang',lang);
    assert.equal(await page.inputValue('#lang'),lang,await page.innerText('#error'));
    assert.equal(await page.innerText('#result'),'Interpreted → 7',lang);
    assert.equal(await page.innerText('#pin'),'Clear breakpoint',lang);
    assert.equal((await page.innerText('#code')).split('    ')[0],event);
  }
  assert.equal(await source.inputValue(),original);
  await page.selectOption('#lang','python');
  await source.fill((await source.inputValue()).replace('> 0','< 0'));
  await page.selectOption('#lang','ruby');
  assert.equal(await source.inputValue(),original.replace('if n > 0','if (n < 0)'));
  assert.equal(await page.innerText('#result'),'Interpreted → -3');
  await page.click('#compare');
  assert.match(await page.innerText('#fork'),/result -3[\s\S]+result 0/);
  await page.selectOption('#target','rust');
  await page.locator('#code button').filter({hasText:'checked_add'}).click();
  assert.match(await source.evaluate(e=>e.value.slice(e.selectionStart,e.selectionEnd)),/total \+= n/);
  const bad=original.replace('total = 0','total = "12"');
  await source.fill(bad);
  await page.selectOption('#level','developer');
  assert.match(await page.innerText('#reason'),/TYPE.*Line 3/);
  await page.selectOption('#level','raw');
  assert.equal(JSON.parse(await page.innerText('#reason')).origin,3);
  await page.click('#jump');
  await page.click('#preview');
  assert.equal(await source.inputValue(),bad);
  await page.click('#apply');
  assert.equal(await page.innerText('#result'),'Interpreted → 19');
  await page.click('#undo');
  assert.equal(await source.inputValue(),bad);
  await page.click('#reset');
  if(process.env.IRON_SHOTS)await page.screenshot({path:join(process.env.IRON_SHOTS,'demo.png'),fullPage:true});
  for(const width of [390,820,1480,1920]){
    await page.setViewportSize({width,height:900});
    for(const route of ['board','journal','demo']){
      await page.click('nav a[href="#'+route+'"]');
      await page.locator('#'+route).waitFor();
      if(route==='board'){
        await page.fill('.filters input','H02');
        await page.locator('#lanes summary').filter({hasText:'H02'}).first().click();
        assert.match(await page.innerText('#lanes'),/node matrix.mjs/);
        await page.fill('.filters input','');
      }
      assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),route+' '+width);
    }
  }
  assert.deepEqual(errors,[]);
  console.log('Editor, 17 views, source mapping, pin, fork, type fix, undo and responsive site passed');
}finally{await browser.close();server.close();}
