// Run with the local launcher. --guest needs the clean dedicated Ruby guest.
import {chromium} from 'playwright-core';
import assert from 'node:assert/strict';
import {readFile,writeFile,mkdir,rename} from 'node:fs/promises';
import {join} from 'node:path';
import {command,temporary} from './native.mjs';
const app='http://127.0.0.1:8789/app/';
const browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL||'msedge'});
const errors=[];
const context=await browser.newContext({viewport:{width:1480,height:960}});
context.on('page',page=>page.on('pageerror',error=>errors.push(error.message)));
context.setDefaultTimeout(8000);
const textAt=(page,selector,value)=>page.locator(selector).filter({hasText:value}).first().waitFor();
const selected=editor=>editor.evaluate(e=>e.value.slice(e.selectionStart,e.selectionEnd));
async function project(dir){
  const page=await context.newPage();
  const root=join(dir,'Notebook');
  await mkdir(root);
  const original="import './b.js'\r\n// café\r\nfunction entry() {}\r\n";
  const up=(await readFile('fixtures/positive.up','utf8')).replace(/\r?\n/g,'\r\n');
  for(const [name,source] of Object.entries({'a.js':original,'b.js':"import './a.js'",'other.js':'export const n=1','positive.up':up}))
    await writeFile(join(root,name),source);
  await page.goto(app+'scene-project.html');
  await textAt(page,'#project','Scene Lab demo');
  await page.locator('#pick').setInputFiles(root);
  await textAt(page,'#project','Notebook');
  const open=name=>page.locator('#files button').filter({hasText:name}).click();
  const editor=page.locator('#pad textarea');
  await open('a.js');
  for(const name of ['b.js','a.js']){
    await page.locator('#network section:last-child button').filter({hasText:name}).click();
    assert.equal(await page.locator('#filename').innerText(),name);
  }
  await page.locator('#symbols button').filter({hasText:'entry'}).click();
  assert.equal(await selected(editor),'function entry() {}');
  await page.fill('#task','Review entry');
  await page.click('#add-task button');
  await textAt(page,'#tasks','a.js · L3');
  await open('other.js');
  await page.getByRole('button',{name:'Review entry'}).click();
  assert.equal(await selected(editor),'function entry() {}');
  const changed=original.replace('b.js','other.js');
  await editor.fill(changed);
  await textAt(page,'#network section:last-child','other.js');
  const [patch]=await Promise.all([page.waitForEvent('download'),page.click('#patch')]);
  await command(root,'git',['init','-q']);
  await command(root,'git',['apply','--check',await patch.path()]);
  await command(root,'git',['apply',await patch.path()]);
  assert.equal(await readFile(join(root,'a.js'),'utf8'),changed);
  console.log('G04 cycle, task, CRLF line selection and downloaded git patch passed');
  page.on('dialog',dialog=>dialog.accept());
  const [review]=await Promise.all([page.waitForEvent('download'),page.click('#bundle')]);
  await rename(join(root,'a.js'),join(root,'moved.js'));
  await writeFile(join(root,'moved.js'),original.replace('// café','// added\r\n// café'));
  await page.locator('#pick').setInputFiles(root);
  await textAt(page,'#files','moved.js');
  await page.locator('#review').setInputFiles(await review.path());
  await textAt(page,'#tasks','moved.js · L4');
  await page.getByRole('button',{name:'Review entry'}).click();
  assert.equal(await selected(editor),'function entry() {}');
  assert.match(await editor.inputValue(),/other\.js'[\s\S]*added/);
  assert.match(await readFile(join(root,'moved.js'),'utf8'),/b\.js/);
  console.log('G07 imported review followed a file move, rebased L3 → L4 and kept both edits');
  await open('positive.up');
  await editor.fill(up.replace('set total','set missing'));
  await page.click('#try');
  await textAt(page,'#feedback','L6');
  assert.equal(await selected(editor),'      set missing = total + n');
  await editor.fill(up);
  const [scene]=await Promise.all([page.waitForEvent('popup'),page.click('#try')]);
  await textAt(scene,'#script-title','UP Lang');
  const script=scene.locator('#pad textarea');
  assert.equal(await script.inputValue(),up.replaceAll('\r',''));
  await scene.fill('#values','[2,-3,5]');
  await textAt(scene,'#result',/^7$/);
  await scene.click('#back');
  const position=await scene.innerText('#position');
  for(const lang of ['rust','go','cpp','csharp','java','crystal','javascript','python','pseudo','up']){
    await scene.selectOption('#edit-mode',lang);
    assert.equal(await scene.inputValue('#edit-mode'),lang,await scene.innerText('#feedback'));
    assert.equal(await scene.innerText('#position'),position);
    assert.equal(await scene.innerText('#result'),'7');
  }
  assert.equal(await script.inputValue(),up.replaceAll('\r',''));
  await script.fill(up.replace('set total','set missing'));
  await scene.click('#feedback button');
  assert.equal(await selected(script),'      set missing = total + n');
  if(!process.argv.includes('--guest'))return;
  const read=async()=> (await fetch('http://127.0.0.1:8792/total?nums=%5B2,-3,5%5D')).json();
  const start=await read();
  assert.deepEqual(start,{result:7,revision:'8a734207db64'});
  // Valid for the active input, overflows for the empty reference input.
  await script.fill('fn edge(nums: [i32]) -> i32\n  let n = 1\n  if length(nums) == 0\n    set n = n + 2147483647\n  end\n  return n\nend');
  await scene.click('#guest');
  await scene.click('#apply-guest');
  await textAt(scene,'#feedback','Line 4');
  assert.equal(await selected(script),'    set n = n + 2147483647');
  assert.deepEqual(await read(),start);
  await script.fill('# Include losses\nfn net(nums: [i32]) -> i32\n  return sum(nums)\nend\n');
  await textAt(scene,'#result',/^4$/);
  await scene.click('#guest');
  await scene.click('#apply-guest');
  await textAt(scene,'#server-state','Staged');
  try{
    const next=await read();
    assert.equal(next.result,4);
    assert.ok((await scene.innerText('#server-state')).includes('Serving '+next.revision));
  }finally{
    await scene.click('#undo-guest');
    await textAt(scene,'#server-state','Rolled back');
    assert.deepEqual(await read(),start);
  }
  console.log('U02 imported UP, browser edit, rejection at L4, served 7 → 4 → 7');
}
try{
  await temporary(project);
  assert.deepEqual(errors,[]);
}finally{await browser.close();}
