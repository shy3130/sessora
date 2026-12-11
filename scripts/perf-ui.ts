// First screen, layout stability and interaction latency for the shipped UI.
// Isolated fixture; never touches the real daemon or ~/.sessora.
// Usage: node scripts/perf-ui.ts [--json]
import {chromium} from '@playwright/test';
import {mkdtempSync,mkdirSync,writeFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {startFixture} from './ui-fixture.ts';

mkdirSync(join(import.meta.dirname,'../.impeccable/audit'),{recursive:true});
const jsonOnly=process.argv.includes('--json');
const root=realpathSync(mkdtempSync(join(tmpdir(),'sessora-perf-'))),home=join(root,'center'),project=join(root,'演示项目');
mkdirSync(home);mkdirSync(join(root,'user'),{recursive:true});mkdirSync(project);
writeFileSync(join(home,'config.json'),JSON.stringify({version:1,poll_ms:60000,sources:[]}));
const {store,client,close}=await startFixture(home,join(root,'user'));
const browser=await chromium.launch();
const report={at:new Date().toISOString(),sessions:40,viewports:{},failures:[]};
try{
  await store.call('source.upsert',{id:'codex',harness:'codex',root_path:root});
  const body='# 演示正文\n\n'+'正文段落用于验证首屏、分页与滚动性能，保持每段长度稳定。\n'.repeat(40);
  for(let n=0;n<40;n++){
    const ts=new Date(Date.now()-n*3600e3).toISOString();
    await store.call('ingest.begin',{run:'s'+n,replace:true,session:{id:'codex:'+n,source_id:'codex',native_id:String(n),cwd:project,title:'性能会话 '+n,updated_at:ts}});
    await store.call('ingest.stage',{run:'s'+n,events:[
      {key:'q',part:'text',order:0,kind:'message.user',ts,text:'演示提问 '+n},
      {key:'a',part:'text',order:1,kind:'message.assistant',ts,text:body},
    ]});
    await store.call('ingest.finish',{run:'s'+n,source_id:'codex',stream:String(n),cursor:{offset:2}});
  }
  await client.call('project.create',{root:project,name:'演示项目'});
  const ui=await client.call('ui.start',{port:0});
  const origin=new URL(ui.url).origin,access=new URL(ui.url).hash.slice(1);
  for(const [name,width,height] of [['desktop',1440,900],['mobile',390,844]] as const){
    const context=await browser.newContext({viewport:{width,height}});
    const page=await context.newPage();
    const errors:string[]=[];
    const rpcCalls:Record<string,number>={};
    page.on('console',message=>{if(message.type()==='error')errors.push(message.text());});
    page.on('pageerror',error=>errors.push(error.message));
    page.on('request',request=>{
      if(!request.url().endsWith('/api/rpc'))return;
      let method='';try{method=request.postDataJSON()?.method||'';}catch{}
      if(method)rpcCalls[method]=(rpcCalls[method]||0)+1;
    });
    await page.addInitScript(()=>{
      (window as any).__cls=0;(window as any).__lcp=0;
      try{new PerformanceObserver(list=>{for(const entry of list.getEntries() as any[])if(!entry.hadRecentInput)(window as any).__cls+=entry.value;}).observe({type:'layout-shift',buffered:true});}catch{}
      try{new PerformanceObserver(list=>{const entries=list.getEntries();(window as any).__lcp=entries.at(-1)?.startTime||0;}).observe({type:'largest-contentful-paint',buffered:true});}catch{}
    });
    const started=Date.now();
    await page.goto(origin+'/?view=library#'+access);
    await page.waitForFunction(()=>document.querySelectorAll('.session-item').length>0,{timeout:15000});
    const catalogMs=Date.now()-started;
    await page.waitForTimeout(1400);
    const metrics=await page.evaluate(()=>({
      cls:Math.round(((window as any).__cls||0)*1000)/1000,
      lcp:Math.round((window as any).__lcp||0),
      navigation:(()=>{const entry=performance.getEntriesByType('navigation')[0] as any;return entry?{ttfb:Math.round(entry.responseStart),dcl:Math.round(entry.domContentLoadedEventEnd),load:Math.round(entry.loadEventEnd)}:null;})(),
      paints:Object.fromEntries(performance.getEntriesByType('paint').map(entry=>[entry.name,Math.round(entry.startTime)])),
    }));
    const row=page.locator('.session-open').first();
    const readerStart=Date.now();
    await row.click();
    await page.waitForFunction(()=>Boolean(document.querySelector('.history-caption')),{timeout:10000});
    const readerMs=Date.now()-readerStart;
    const scroll=await page.evaluate(async()=>{
      const list=document.querySelector('.session-list') as HTMLElement|null;
      if(!list)return {frames:0,long:0};
      let frames=0,long=0,last=performance.now();const start=performance.now();
      while(performance.now()-start<600){
        await new Promise(resolve=>requestAnimationFrame(resolve));
        const now=performance.now();frames++;if(now-last>32)long++;last=now;list.scrollTop+=40;
      }
      return {frames,long};
    });
    const domNodes=await page.evaluate(()=>document.querySelectorAll('*').length);
    report.viewports[name]={catalogMs,readerMs,...metrics,...scroll,domNodes,rpcCalls,consoleErrors:errors};
    await context.close();
  }
  for(const [name,value] of Object.entries<any>(report.viewports)){
    if(value.cls>0.05)report.failures.push(name+' layout shift '+value.cls);
    if(!value.navigation||value.catalogMs>800)report.failures.push(name+' catalog '+value.catalogMs+'ms');
    if(value.readerMs>800)report.failures.push(name+' reader '+value.readerMs+'ms');
    if(value.consoleErrors.length)report.failures.push(name+' console errors '+value.consoleErrors.length);
    if(value.frames&&value.long>Math.ceil(value.frames*0.2))report.failures.push(name+' long frames '+value.long+'/'+value.frames);
    if(value.domNodes>2600)report.failures.push(name+' dom nodes '+value.domNodes);
    if((value.rpcCalls['sessions.list']||0)>2)report.failures.push(name+' duplicate sessions.list '+(value.rpcCalls['sessions.list']||0));
    if((value.rpcCalls['sessions.read']||0)>2)report.failures.push(name+' duplicate sessions.read '+(value.rpcCalls['sessions.read']||0));
    if((value.rpcCalls['sessions.search']||0)>0)report.failures.push(name+' unexpected sessions.search on boot');
  }
  writeFileSync(join(import.meta.dirname,'../.impeccable/audit/perf.json'),JSON.stringify(report,null,2)+'\n');
  if(jsonOnly)console.log(JSON.stringify(report,null,2));
  else{
    console.log('UI performance — '+report.at);
    for(const [name,value] of Object.entries<any>(report.viewports)){
      console.log('  '+name+': catalog '+value.catalogMs+'ms, reader '+value.readerMs+'ms, CLS '+value.cls+', LCP '+value.lcp+'ms, DCL '+(value.navigation?.dcl??'?')+'ms, long frames '+value.long+'/'+value.frames+', DOM '+value.domNodes+', RPC '+JSON.stringify(value.rpcCalls));
    }
    console.log('report: .impeccable/audit/perf.json');
    if(report.failures.length){console.error('perf budget exceeded: '+report.failures.join('; '));process.exitCode=1;}
  }
}finally{
  await browser.close();await close();rmSync(root,{recursive:true,force:true});
}
