import {chromium} from 'playwright-core';
import assert from 'node:assert/strict';
import {join} from 'node:path';
const browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL||'msedge'});
const failures=[];
try{
  const routes={
    index:'.editor-panel,.method-rail,.insights-panel,.code-map,.playground-visualizer',
    practice:'.problem-head,.briefing,.statement,.workbench,.problem-list-panel,#practice-insights',
    learn:'.lesson-pane,.lesson-main,.lesson-section,.study-step',
    'scene-lab':'.panel',
    'scene-project':'.panel'
  };
  for(const [route,selectors] of Object.entries(routes)){
    for(const [width,height] of [[390,844],[820,1024],[1480,960],[1920,1080]]){
    const page=await browser.newPage({reducedMotion:'reduce',viewport:{width,height}});
    await page.goto('http://127.0.0.1:8789/app/'+route+'.html',{waitUntil:'domcontentloaded'});
    await page.locator(selectors).first().waitFor({state:'attached',timeout:6000});
    await page.waitForTimeout(500);
    if(route==='practice'){
      const start=page.locator('#quick-code:visible,#briefing-start:visible').first();
      if(await start.isVisible())await start.click();
      await page.locator('.workbench').waitFor({timeout:5000});
    }
      await page.waitForTimeout(260);
      const result=await page.evaluate(selectors=>{
        const nodes=[...document.querySelectorAll(selectors)].filter(el=>el.offsetWidth&&el.offsetHeight&&el.checkVisibility()&&!el.closest('details:not([open])'));
        const issues=[],name=el=>el.id||el.className||el.tagName;
        if(document.documentElement.scrollWidth>innerWidth+1)issues.push('page overflow '+document.documentElement.scrollWidth);
        for(const [i,a] of nodes.entries()){
          const r=a.getBoundingClientRect();
          for(const b of nodes.slice(i+1)){
            if(a.contains(b)||b.contains(a))continue;
            const s=b.getBoundingClientRect();
            const x=Math.min(r.right,s.right,innerWidth)-Math.max(r.left,s.left,0);
            const y=Math.min(r.bottom,s.bottom)-Math.max(r.top,s.top);
            if(x>2&&y>2)issues.push(name(a)+' overlaps '+name(b)+' by '+Math.round(x)+'×'+Math.round(y));
          }
        }
        return {panes:nodes.map(name),issues};
      },selectors);
      console.log(route,width,result.panes.join(', '),result.issues.join(', '));
      if(!result.panes.length||result.issues.length)failures.push([route,width,result]);
      if(process.env.IRON_SHOTS)await page.screenshot({path:join(process.env.IRON_SHOTS,route+'-'+width+'.png')});
    await page.close();
    }
  }
  assert.deepEqual(failures,[]);
}finally{await browser.close();}
