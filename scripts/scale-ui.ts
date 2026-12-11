// Scaled fixture audit: 1,200 sessions across 3 projects and 2 sources.
// Measures boot, pagination, search, project/source filtering, reader open and
// long-list scrolling against budgets. Isolated; never touches real centers.
// Usage: node scripts/scale-ui.ts [--json]
import {chromium} from '@playwright/test';
import {mkdtempSync,mkdirSync,writeFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {startFixture} from './ui-fixture.ts';

mkdirSync(join(import.meta.dirname,'../.impeccable/audit'),{recursive:true});
const jsonOnly=process.argv.includes('--json');
const SESSIONS=1200,PROJECTS=3,SOURCES=['codex','dsh'];
const root=realpathSync(mkdtempSync(join(tmpdir(),'sessora-scale-'))),home=join(root,'center');
const projects=Array.from({length:PROJECTS},(_,index)=>join(root,'项目 '+(index+1)));
mkdirSync(home);mkdirSync(join(root,'user'),{recursive:true});for(const dir of projects)mkdirSync(dir);
writeFileSync(join(home,'config.json'),JSON.stringify({version:1,poll_ms:60000,sources:[]}));
const {store,client,close}=await startFixture(home,join(root,'user'));
const browser=await chromium.launch();
const report={at:new Date().toISOString(),sessions:SESSIONS,fixtureMs:0,measurements:{},failures:[]};
try{
  const fixtureStart=Date.now();
  for(const source of SOURCES)await store.call('source.upsert',{id:source,harness:source,root_path:root});
  const body='# 规模验证\n\n'+Array.from({length:12},(_,index)=>'第 '+(index+1)+' 段：这段正文用于验证大规模数据下的分页、搜索与阅读，包含关键词分页以便命中。').join('\n');
  for(let n=0;n<SESSIONS;n++){
    const source=SOURCES[n%SOURCES.length],dir=projects[n%PROJECTS],ts=new Date(Date.now()-n*36e5).toISOString();
    await store.call('ingest.begin',{run:'s'+n,replace:true,session:{id:source+':'+n,source_id:source,native_id:String(n),cwd:dir,title:'规模会话 '+n,updated_at:ts}});
    await store.call('ingest.stage',{run:'s'+n,events:[
      {key:'q',part:'text',order:0,kind:'message.user',ts,text:'规模提问 '+n+'：分页与搜索。'},
      {key:'a',part:'text',order:1,kind:'message.assistant',ts,text:body},
    ]});
    await store.call('ingest.finish',{run:'s'+n,source_id:source,stream:String(n),cursor:{offset:2}});
  }
  for(const dir of projects)await client.call('project.create',{root:dir,name:dir.split('/').at(-1)!});
  report.fixtureMs=Date.now()-fixtureStart;
  const ui=await client.call('ui.start',{port:0});
  const origin=new URL(ui.url).origin,access=new URL(ui.url).hash.slice(1);
  const context=await browser.newContext({viewport:{width:1440,height:900}});
  const page=await context.newPage();
  const errors:string[]=[];
  page.on('console',message=>{if(message.type()==='error')errors.push(message.text());});
  page.on('pageerror',error=>errors.push(error.message));
  await page.addInitScript(()=>{
    (window as any).__cls=0;
    try{new PerformanceObserver(list=>{for(const entry of list.getEntries() as any[])if(!entry.hadRecentInput)(window as any).__cls+=entry.value;}).observe({type:'layout-shift',buffered:true});}catch{}
  });
  const time=async action=>{const start=Date.now();await action();return Date.now()-start;};
  const bootMs=await time(async()=>{
    await page.goto(origin+'/?view=library#'+access);
    await page.waitForFunction(()=>document.querySelectorAll('.session-item').length>0,{timeout:20000});
  });
  const initial=await page.evaluate(()=>({rows:document.querySelectorAll('.session-item').length,cls:Math.round(((window as any).__cls||0)*1000)/1000}));
  const pagination:number[]=[],paginationDebug:any[]=[];
  for(let pageIndex=0;pageIndex<4;pageIndex++){
    const before=await page.locator('.session-item').count();
    const more=page.getByRole('button',{name:'加载更多会话'});
    if(!await more.count())break;
    const started=Date.now();
    await more.first().click();
    let after=before;
    for(let tick=0;tick<24;tick++){
      await page.waitForTimeout(250);
      after=await page.locator('.session-item').count();
      if(after>before)break;
    }
    pagination.push(Date.now()-started);
    paginationDebug.push({before,after,loading:await page.evaluate(()=>Boolean(document.querySelector('#catalog .loading'))),error:await page.evaluate(()=>Boolean(document.querySelector('.catalog-error'))),foot:await page.evaluate(()=>(document.querySelector('.catalog-foot')?.textContent||'').replace(/\s+/g,' ').slice(0,70))});
    if(after<=before)break;
  }
  report.measurements.paginationDebug=paginationDebug;
  const rowsAfter=await page.locator('.session-item').count();
  if(rowsAfter<=initial.rows){
    report.measurements.rowsAfter=rowsAfter;
    report.failures.push('pagination appended no rows');
    writeFileSync(join(import.meta.dirname,'../.impeccable/audit/scale.json'),JSON.stringify(report,null,2)+'\n');
    console.log(JSON.stringify({paginationDebug,initial,rowsAfter},null,2));
    await context.close();
    process.exitCode=1;
  }
  const step=async(name,action)=>{
    try{const value=await action();report.measurements[name+'_error']=undefined;return value;}
    catch(error){report.failures.push(name+' failed: '+String(error).split('\n')[0]);return null;}
  };
  const searchMs=await step('search',()=>time(async()=>{
    await page.locator('#session-search').fill('规模验证');
    await page.waitForFunction(()=>document.querySelectorAll('.search-result').length>0,undefined,{timeout:15000});
  }));
  const searchInfo=await page.evaluate(()=>({hits:document.querySelectorAll('.search-result').length,announce:(document.querySelector('.search-announcer')?.textContent||'').trim()}));
  await page.locator('#session-search').fill('').catch(()=>{});
  await page.waitForTimeout(900);
  const projectMs=await step('project',()=>time(async()=>{
    const options=await page.evaluate(()=>[...document.querySelectorAll('#home-project option')].map(option=>option.textContent));
    const input=page.locator('#home-project');if(!await input.count())return;
    const index=options.findIndex(text=>(text||'').includes('项目 2'));
    if(index>=0){await input.selectOption({index});await page.waitForFunction(()=>document.querySelectorAll('.session-item').length>0,undefined,{timeout:15000});}
  }));
  await page.locator('#home-project').selectOption('').catch(()=>{});
  await page.waitForTimeout(900);
  const readerMs=await step('reader',()=>time(async()=>{
    await page.waitForFunction(()=>document.querySelectorAll('.session-item').length>0,undefined,{timeout:15000});
    const row=page.locator('.session-open').first();
    if(await row.count()){await row.click();await page.waitForFunction(()=>Boolean(document.querySelector('.history-caption')),undefined,{timeout:15000});}
  }));
  const desktopDomNodes=await page.evaluate(()=>document.querySelectorAll('*').length);
  const scroll=await step('scroll',()=>page.evaluate(async()=>{
    const list=document.querySelector('.session-list') as HTMLElement|null;
    if(!list)return {frames:0,long:0};
    let frames=0,long=0,last=performance.now();const start=performance.now();
    while(performance.now()-start<700){
      await new Promise(resolve=>requestAnimationFrame(resolve));
      const now=performance.now();frames++;if(now-last>32)long++;last=now;list.scrollTop+=60;
    }
    return {frames,long};
  }))??{frames:0,long:0};
  const final=await page.evaluate(()=>({cls:Math.round(((window as any).__cls||0)*1000)/1000}));
  report.measurements={bootMs,initial,rowsAfter,pagination,searchMs,searchInfo,projectMs,readerMs,scroll,final,desktopDomNodes};
  const averagePagination=pagination.length?Math.round(pagination.reduce((sum,value)=>sum+value,0)/pagination.length):0;
  const search=searchMs??0,project=projectMs??0,reader=readerMs??0;
  if(bootMs>1200)report.failures.push('boot '+bootMs+'ms');
  if(averagePagination>1000)report.failures.push('pagination avg '+averagePagination+'ms');
  if(searchMs!==null&&search>1500)report.failures.push('search '+search+'ms');
  if(projectMs!==null&&project>800)report.failures.push('project filter '+project+'ms');
  if(readerMs!==null&&reader>800)report.failures.push('reader '+reader+'ms');
  if(desktopDomNodes>4000)report.failures.push('desktop DOM '+desktopDomNodes);
  if(rowsAfter<=initial.rows)report.failures.push('pagination appended no rows');
  if(searchInfo.hits<1)report.failures.push('search returned no hits');
  if(scroll.frames&&scroll.long>Math.ceil(scroll.frames*0.2))report.failures.push('long frames '+scroll.long+'/'+scroll.frames);
  if(final.cls>0.05)report.failures.push('layout shift '+final.cls);
  if(errors.length)report.failures.push('console errors '+errors.length+': '+errors.slice(0,2).join(' | '));
  await context.close();
  // Mobile viewport: same fixture, narrower layout and one pagination step.
  const mobileContext=await browser.newContext({viewport:{width:390,height:844}});
  const mobile=await mobileContext.newPage();
  const mobileErrors:string[]=[];
  mobile.on('console',message=>{if(message.type()==='error')mobileErrors.push(message.text());});
  mobile.on('pageerror',error=>mobileErrors.push(error.message));
  const mobileBoot=Date.now();
  await mobile.goto(origin+'/?view=library#'+access);
  await mobile.waitForFunction(()=>document.querySelectorAll('.session-item').length>0,undefined,{timeout:20000});
  const mobileBootMs=Date.now()-mobileBoot;
  const mobileRows=await mobile.locator('.session-item').count();
  const mobileMore=mobile.getByRole('button',{name:'加载更多会话'});
  const mobilePagination=await step('mobilePagination',async()=>{
    if(!await mobileMore.count())return 0;
    const started=Date.now();
    await mobileMore.first().click();
    await mobile.waitForFunction(value=>document.querySelectorAll('.session-item').length>value,mobileRows,{timeout:15000});
    return Date.now()-started;
  });
  const mobileScroll=await step('mobileScroll',()=>mobile.evaluate(async()=>{
    const list=document.querySelector('.session-list') as HTMLElement|null;
    if(!list)return {frames:0,long:0};
    let frames=0,long=0,last=performance.now();const start=performance.now();
    while(performance.now()-start<600){
      await new Promise(resolve=>requestAnimationFrame(resolve));
      const now=performance.now();frames++;if(now-last>32)long++;last=now;list.scrollTop+=50;
    }
    return {frames,long};
  }))??{frames:0,long:0};
  const mobileDomNodes=await mobile.evaluate(()=>document.querySelectorAll('*').length);
  const mobileReader=await step('mobileReader',()=>time(async()=>{
    const row=mobile.locator('.session-open').first();
    if(await row.count()){await row.click();await mobile.waitForFunction(()=>Boolean(document.querySelector('.history-caption')),undefined,{timeout:15000});}
  }));
  report.measurements.mobile={bootMs:mobileBootMs,rows:mobileRows,paginationMs:mobilePagination,readerMs:mobileReader,scroll:mobileScroll,domNodes:mobileDomNodes,errors:mobileErrors.length};
  if(mobileBootMs>1200)report.failures.push('mobile boot '+mobileBootMs+'ms');
  if(mobilePagination!==null&&mobilePagination>1200)report.failures.push('mobile pagination '+mobilePagination+'ms');
  if(mobileReader!==null&&mobileReader>800)report.failures.push('mobile reader '+mobileReader+'ms');
  if(mobileScroll.frames&&mobileScroll.long>Math.ceil(mobileScroll.frames*0.2))report.failures.push('mobile long frames '+mobileScroll.long+'/'+mobileScroll.frames);
  if(mobileDomNodes>4000)report.failures.push('mobile DOM '+mobileDomNodes);
  if(mobileErrors.length)report.failures.push('mobile console errors '+mobileErrors.length);
  await mobileContext.close();
  writeFileSync(join(import.meta.dirname,'../.impeccable/audit/scale.json'),JSON.stringify(report,null,2)+'\n');
  if(jsonOnly)console.log(JSON.stringify(report,null,2));
  else{
    console.log('UI scale audit — '+report.at);
    console.log('  fixture '+SESSIONS+' sessions in '+report.fixtureMs+'ms');
    console.log('  boot '+bootMs+'ms (rows '+initial.rows+'), pagination '+pagination.join('/')+'ms -> '+rowsAfter+' rows, search '+String(searchMs)+'ms ('+searchInfo.hits+' hits), project '+String(projectMs)+'ms, reader '+String(readerMs)+'ms, CLS '+final.cls+', long frames '+scroll.long+'/'+scroll.frames);
    console.log('  mobile boot '+mobileBootMs+'ms, pagination '+String(mobilePagination)+'ms, reader '+String(mobileReader)+'ms, long frames '+mobileScroll.long+'/'+mobileScroll.frames+', DOM '+mobileDomNodes+', console errors '+mobileErrors.length);
    console.log('report: .impeccable/audit/scale.json');
    if(report.failures.length){console.error('scale budget exceeded: '+report.failures.join('; '));process.exitCode=1;}
  }
}finally{
  await browser.close();await close();rmSync(root,{recursive:true,force:true});
}
