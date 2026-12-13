import {chromium} from 'playwright-core';
import assert from 'node:assert/strict';
import {languages} from './dialects.mjs';
import {join} from 'node:path';
import {temporary,command} from './native.mjs';
import {readFile} from 'node:fs/promises';
export async function checkShowcase(browser,base,native=false){
  const errors=[];
  const page=await browser.newPage({viewport:{width:1440,height:970}});
  page.setDefaultTimeout(10000);
  page.on('pageerror',err=>errors.push(err.message));
  await page.goto(base+'#showcase');
  const confirmed=value=>page.locator('#confirmed').filter({hasText:value}).waitFor();
  await confirmed('7 · matched');
  if(process.env.IRON_SHOTS)await page.screenshot({path:join(process.env.IRON_SHOTS,'showcase.png'),fullPage:true});
  const source=page.locator('#draft'),original=await source.inputValue();
  const timings=await source.evaluate(el=>{
    const samples=[],original=el.value;
    for(let i=0;i<110;i++){
      const start=performance.now();
      el.value=original.replace('> 0',i%2?'> 0':'< 0');
      el.dispatchEvent(new Event('input',{bubbles:true}));
      const value=Number.parseInt(document.getElementById('fast').textContent);
      if(value!==(i%2?7:-3))throw Error('Stale result');
      if(i>=10)samples.push(performance.now()-start);
    }
    samples.sort((a,b)=>a-b);
    return {median:samples[49],p95:samples[94]};
  });
  console.log('100 synchronous edits, preview and DOM updates before paint in ms',timings);
  const save=page.waitForEvent('download');
  await page.click('#save-case');
  const saved=await save;
  const bytes=await readFile(await saved.path());
  assert.equal(JSON.parse(bytes).expected,7);
  await page.click('[data-case="1"]');
  await page.setInputFiles('#open-file',{name:'case.json',mimeType:'application/json',buffer:bytes});
  await page.locator('#tip').filter({hasText:'Recorded result and trace matched'}).waitFor();
  assert.equal(await page.inputValue('#from'),'up');
  await page.click('[data-case="0"]');
  for(const lang of [...languages,'pseudo','up']){
    await page.selectOption('#to',lang);
    assert((await page.innerText('#projection')).length>20,lang);
  }
  await page.selectOption('#to','rust');
  await page.click('#edit-up');
  await source.fill((await source.inputValue()).replace('> 0','< 0'));
  await confirmed('-3 · matched');
  assert.match(await page.innerText('#projection'),/< \(0i32\)/);
  await page.click('#prev-event');
  const step=await page.innerText('#moment');
  await page.click('#deep-link');
  await page.locator('#result').filter({hasText:'Interpreted → -3'}).waitFor();
  assert.equal((await page.innerText('#code')).split(' ')[1],step.split(' ')[1]);
  await page.click('nav a[href="#showcase"]');
  await page.click('[data-case="0"]');
  const download=page.waitForEvent('download');
  await page.click('#save-app');
  const file=await download;
  await temporary(async dir=>{
    await file.saveAs(join(dir,'score.rs'));
    const path=join(dir,process.platform==='win32'?'score.exe':'score');
    await command(dir,'rustc',['-O','score.rs','-o',path]);
    assert.equal(await command(dir,path,['2','-3','5']),'7');
  });
  await page.click('[data-case="4"]');
  await confirmed('E0080');
  for(const lang of [...languages,'pseudo','up']){
    await page.selectOption('#from',lang);
    assert.equal(await page.inputValue('#from'),lang);
    assert.match(await page.innerText('#problem'),/line \d+/);
  }
  await confirmed('E0080');
  await page.click('#problem-line');
  assert.match(await source.evaluate(el=>el.value.slice(el.selectionStart,el.selectionEnd)),/total/);
  await page.click('[data-case="0"]');
  for(const n of [1,5,2,0])await source.fill(original.replace('> 0','> '+n));
  await confirmed('7 · matched');
  await source.fill(original.replace('> 0','> 11'));
  if(native){
    await confirmed('0 · matched');
    await page.fill('#sample','[13,14]');
    await confirmed('27 · matched');
    assert.match(await page.innerText('#proof-note'),/Reused/);
  }else await confirmed('Preview only');
  await source.fill('def broken(');
  assert.equal(await page.innerText('#confirmed'),'—');
  assert.equal(await page.innerText('#universal'),'');
  await page.click('[data-case="2"]');await confirmed('38 · matched');
  for(const width of [390,820,1480]){
    await page.setViewportSize({width,height:850});
    for(const route of ['up','showcase']){
      await page.click('nav a[href="#'+route+'"]');
      await page.locator('#'+route).waitFor();
      assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),route+' '+width);
    }
  }
  assert.deepEqual(errors,[]);
  await page.context().close();
  console.log('Showcase passed · 17 readers and writers, E0080, app export, linked trace, stale edits, responsive guides · '+(native?'native':'Rust/WASM'));
}
if(import.meta.main){
  const browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL||'msedge'});
  try{await checkShowcase(browser,process.argv[2]||'http://127.0.0.1:8793/',!process.argv[2]);}
  finally{await browser.close();}
}
