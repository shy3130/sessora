// UI audit: semantics, contrast, touch targets, overflow and dialogs across every page.
// Isolated fixture home/user; never touches the real daemon or ~/.sessora.
// Usage: node scripts/audit-ui.ts [--json] [--no-shot]
import {chromium,firefox,webkit} from '@playwright/test';
import {chmodSync,mkdtempSync,mkdirSync,writeFileSync,rmSync,realpathSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {startFixture} from './ui-fixture.ts';

const auditDir=join(import.meta.dirname,'../.impeccable/audit');
mkdirSync(auditDir,{recursive:true});
const root=realpathSync(mkdtempSync(join(auditDir,'.fixture-audit-'))),home=join(root,'center'),user=join(root,'user');
const normalA=join(root,'示例项目'),normalB=join(root,'第二个项目'),temporary=mkdtempSync(join(tmpdir(),'sessora-audit-temp-'));
const longProject=join(root,'这是一个非常长的项目名称用于验证界面在极端情况下如何收束并且不会撑破布局','并且这里还有第二层很长的目录名称继续拉开路径长度');
const longTitle='非常长的会话标题用于验证阅读器标题在极端情况下会截断为两行并且不会撑破布局或遮住操作按钮同时目录行也要保持单行省略显示'.repeat(2);
// One directory per viewport width keeps every add-project run first-time.
const thirds=[[1440,'第三个项目'],[640,'第三个项目-缩放'],[390,'第三个项目-窄屏'],[320,'第三个项目-小屏']].map(([width,name])=>[width,join(root,String(name))]);
mkdirSync(home);mkdirSync(user);for(const dir of [normalA,normalB,longProject,...thirds.map(([,dir])=>dir)])mkdirSync(dir,{recursive:true});
writeFileSync(join(home,'config.json'),JSON.stringify({version:1,poll_ms:60000,sources:[]}));
mkdirSync(join(user,'.dsh/profiles/desktop'),{recursive:true});
writeFileSync(join(user,'.dsh/profiles/desktop/cordis.patch.yml'),'- id: preserved\n  name: existing-model\n');

const longCodeLine="const veryLongLine = '"+('x'.repeat(220))+"';";
const markdown=['# 登录方案与验证','','已经完成接口设计，接着验证。**重点**：保留来源。','','| 检查 | 状态 | 说明 |','| :--- | :---: | ---: |','| 项目隔离 | 通过 | 不同项目互不影响 |','| 窄屏 | 通过 | 320px 无横向溢出 |','','## 验证细节','','### 细分说明','','1. 第一层','   - 嵌套项 A','   - 嵌套项 B','2. 第二层','','| 列一 | 列二 | 列三 | 列四 | 列五 | 列六 | 列七 | 列八 |','| --- | --- | --- | --- | --- | --- | --- | --- |','| 很长的单元格内容用于测试横向滚动区域 | 内容二 | 内容三 | 内容四 | 内容五 | 内容六 | 内容七 | 内容八 |','','```js','const safe = "<img src=x onerror=alert(1)>";','```','','```js',longCodeLine,'```','','> 外层引用：保留出处。','>','> > 内层引用：核对原文。','','- [x] 已完成','- [ ] 待验证','','[安全链接](https://example.com/docs)','',
'![部署架构示意](https://example.com/diagram.png "架构说明")','',
'![像素占位图](data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==)',''].join('\n');

const {store,client,close}=await startFixture(home,user);
// AUDIT_BROWSER=chromium|firefox|webkit runs the same states in another engine.
const browserName=String(process.env.AUDIT_BROWSER||'chromium').toLowerCase();
const browser=await ({chromium,firefox,webkit}[browserName]||chromium).launch();
const args=new Set(process.argv.slice(2)),jsonOnly=args.has('--json'),noShot=args.has('--no-shot');
// AUDIT_SCENARIO=empty seeds nothing and audits the first-run states instead.
const scenario=String(process.env.AUDIT_SCENARIO||'');
const emptyScenario=scenario==='empty';
// One first-run directory per viewport keeps each add-project first-time.
const firstRuns=[[1440,'第一个项目'],[640,'第一个项目-缩放'],[390,'第一个项目-窄屏'],[320,'第一个项目-小屏']].map(([width,name])=>[width,join(root,String(name))]);
if(emptyScenario)for(const [,dir] of firstRuns)mkdirSync(dir,{recursive:true});
// AUDIT_STATES / AUDIT_WIDTHS narrow a run while iterating; full runs leave both empty.
const onlyStates=String(process.env.AUDIT_STATES||'').split(',').map(value=>value.trim()).filter(Boolean);
const onlyWidths=String(process.env.AUDIT_WIDTHS||'').split(',').map(value=>Number(value)).filter(Boolean);
const report={at:new Date().toISOString(),scenario:String(process.env.AUDIT_SCENARIO||'default'),browser:String(process.env.AUDIT_BROWSER||'chromium'),clipboardReadable:browserName==='chromium',states:[],console:[],pageErrors:[],hard:0,warn:0};

// Runs inside the page. Returns {issues:[{type,severity,detail}],meta}.
async function auditPage(page,{narrow}){
  return page.evaluate(({narrow})=>{
    const issues=[];const add=(type,severity,detail)=>issues.push({type,severity,detail});
    const parseColor=value=>{const match=String(value||'').match(/rgba?\(([^)]+)\)/);if(!match)return null;const parts=match[1].split(/[,/ ]+/).filter(Boolean).map(Number);if(parts.length<3||parts.some(Number.isNaN))return null;return {r:parts[0],g:parts[1],b:parts[2],a:parts.length>3?parts[3]:1};};
    const channel=value=>{value/=255;return value<=.03928?value/12.92:Math.pow((value+.055)/1.055,2.4);};
    const luminance=color=>.2126*channel(color.r)+.7152*channel(color.g)+.0722*channel(color.b);
    const ratio=(a,b)=>{const l1=luminance(a),l2=luminance(b);return (Math.max(l1,l2)+.05)/(Math.min(l1,l2)+.05);};
    const visible=element=>{if(!element)return false;const style=getComputedStyle(element);if(style.display==='none'||style.visibility==='hidden'||Number(style.opacity)===0)return false;const rect=element.getBoundingClientRect();return rect.width>0.5&&rect.height>0.5;};
    const accName=element=>{
      const label=element.getAttribute('aria-label');
      if(label&&label.trim())return label.trim();
      const labelled=element.getAttribute('aria-labelledby');
      if(labelled){const text=labelled.split(/\s+/).map(id=>document.getElementById(id)?.textContent||'').join(' ').trim();if(text)return text;}
      const text=(element.textContent||'').replace(/\s+/g,' ').trim();
      if(text)return text;
      const title=element.getAttribute('title');if(title&&title.trim())return title.trim();
      if(element.tagName==='IMG')return (element.getAttribute('alt')||'').trim();
      const id=element.id;
      if(id){const explicit=document.querySelector('label[for="'+CSS.escape(id)+'"]');if(explicit&&explicit.textContent.trim())return explicit.textContent.trim();}
      const wrapped=element.closest('label');if(wrapped&&wrapped.textContent.trim())return wrapped.textContent.trim();
      return '';
    };
    const resolveBackground=element=>{
      const layers=[];let current=element;
      while(current&&current!==document.documentElement){const color=parseColor(getComputedStyle(current).backgroundColor);if(color&&color.a>0)layers.push(color);current=current.parentElement;}
      let base={r:255,g:255,b:255,a:1};
      for(let index=layers.length-1;index>=0;index--){const layer=layers[index];base={r:layer.r*layer.a+base.r*(1-layer.a),g:layer.g*layer.a+base.g*(1-layer.a),b:layer.b*layer.a+base.b*(1-layer.a),a:1};}
      return base;
    };
    const composite=(foreground,background)=>({r:foreground.r*foreground.a+background.r*(1-foreground.a),g:foreground.g*foreground.a+background.g*(1-foreground.a),b:foreground.b*foreground.a+background.b*(1-foreground.a),a:1});

    // headings and landmarks
    const headings=[...document.querySelectorAll('h1,h2,h3,h4,h5,h6')].filter(element=>visible(element)&&!element.closest('.markdown-body'));
    const levels=headings.map(element=>Number(element.tagName.slice(1)));
    if(levels[0]!==1)add('heading','hard','first visible heading is h'+levels[0]);
    if(levels.filter(level=>level===1).length!==1)add('heading','hard','expected exactly one h1, found '+levels.filter(level=>level===1).length);
    for(let index=1;index<levels.length;index++)if(levels[index]-levels[index-1]>1)add('heading','hard','heading level jumps h'+levels[index-1]+' -> h'+levels[index]);
    if(document.querySelectorAll('main').length!==1)add('landmark','hard','expected exactly one main, found '+document.querySelectorAll('main').length);
    if(document.querySelectorAll('nav').length<1)add('landmark','hard','no nav landmark');

    // duplicate ids
    const ids=new Map();for(const element of document.querySelectorAll('[id]'))ids.set(element.id,(ids.get(element.id)||0)+1);
    for(const [id,count] of ids)if(count>1)add('duplicate-id','hard',id+' × '+count);

    // images and aria references
    for(const image of document.querySelectorAll('img'))if(!image.hasAttribute('alt'))add('image-alt','hard',image.outerHTML.slice(0,120));
    for(const element of document.querySelectorAll('[aria-labelledby],[aria-describedby],[aria-controls],[aria-activedescendant]')){
      for(const attribute of ['aria-labelledby','aria-describedby','aria-controls','aria-activedescendant']){
        const value=element.getAttribute(attribute);if(!value)continue;
        for(const id of value.split(/\s+/).filter(Boolean))if(!document.getElementById(id))add('aria-ref','hard','dangling '+attribute+'="'+id+'"');
      }
    }

    // accessible names
    for(const element of document.querySelectorAll('a[href],button,input,select,textarea,summary,[role="button"],[role="link"]')){
      if(!visible(element))continue;
      if(element.tagName==='INPUT'&&['hidden'].includes(element.type))continue;
      if(!accName(element))add('name','hard',element.tagName.toLowerCase()+':'+String(element.className||'').slice(0,40)+' has no accessible name');
    }

    // live regions must not contain controls
    for(const region of document.querySelectorAll('[aria-live],[role="status"],[role="alert"]')){
      if(region.querySelector('a[href],button,input,select,textarea,[role="button"]'))add('live-control','hard','live region contains interactive control: '+region.tagName.toLowerCase()+'.'+String(region.className||'').slice(0,40));
    }

    // touch targets on narrow screens
    if(narrow){
      const interactive=[...document.querySelectorAll('a[href],button,input:not([type=hidden]),select,textarea,summary,[role="button"],[role="link"],[tabindex]:not([tabindex="-1"])')];
      for(const element of interactive){
        if(!visible(element))continue;
        if(element.closest('.markdown-body'))continue;
        const target=element.tagName==='INPUT'&&['checkbox','radio'].includes(element.type)?element.closest('label')||element:element;
        const rect=target.getBoundingClientRect();
        const width=rect.width,height=rect.height;
        if(width<23.5||height<23.5)add('target','hard','target <24px: '+Math.round(width)+'×'+Math.round(height)+' '+element.tagName.toLowerCase()+'.'+String(element.className||'').slice(0,32));
        else if(width<43.5||height<43.5)add('target','warn','target <44px: '+Math.round(width)+'×'+Math.round(height)+' '+element.tagName.toLowerCase()+'.'+String(element.className||'').slice(0,32));
      }
    }

    // Type scale: chrome text uses the documented 10-22px steps.
    const typeScale=[10,11,12,13,14,15,16,17,18,19,20,21,22];
    const offScale=new Map();
    // contrast for visible text nodes
    const walker=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT);
    const seen=new Set();
    while(walker.nextNode()){
      const node=walker.currentNode;const text=(node.textContent||'').replace(/\s+/g,' ').trim();
      if(!text)continue;
      const parent=node.parentElement;if(!parent||seen.has(parent))continue;seen.add(parent);
      if(parent.closest('script,style,noscript,svg,[aria-hidden="true"]'))continue;
      if(!visible(parent))continue;
      const style=getComputedStyle(parent);
      if(Number(style.opacity)===0)continue;
      const foreground=parseColor(style.color);if(!foreground)continue;
      const background=resolveBackground(parent);
      const composited=composite(foreground,background);
      const value=ratio(composited,background);
      const size=parseFloat(style.fontSize)||14,bold=(Number(style.fontWeight)||400)>=700;
      const large=size>=24||(bold&&size>=18.66);
      const minimum=large?3:4.5;
      if(value<minimum)add('contrast','hard',value.toFixed(2)+':1 (<'+minimum+') '+size+'px "'+text.slice(0,42)+'"');
      if(!parent.closest('.markdown-body')){
        const rounded=Math.round(size*10)/10;
        if(!typeScale.some(step=>Math.abs(step-rounded)<=0.2))offScale.set(String(rounded),(offScale.get(String(rounded))||0)+1);
        if(rounded<9.8)add('type-scale','hard','text below 10px: '+rounded+'px "'+text.slice(0,32)+'"');
      }
    }

    if(offScale.size)add('type-scale','warn','off-scale sizes: '+[...offScale].map(([size,count])=>size+'px×'+count).join(', '));
    // document overflow
    const overflow=Math.max(document.documentElement.scrollWidth,document.body.scrollWidth);
    if(overflow>innerWidth+1)add('overflow','hard','document scrollWidth '+overflow+' > '+innerWidth);

    return {issues,meta:{title:document.title,h1:document.querySelector('h1')?.textContent||'',scrollHeight:document.documentElement.scrollHeight}};
  },{narrow});
}

let currentOrigin='',currentAccess='';
// A query change forces a document navigation; a hash-only change would leave the
// already-mounted shell in place, so the access hash is only used for the first load.
const viewUrl=view=>{const url=new URL(currentOrigin);url.searchParams.set('view',view);return url.href;};
const settle=async page=>{
  await page.waitForFunction(()=>{
    if(document.body.dataset.authorized==='false')return true; // access screen
    const workspace=document.querySelector('#workspace');
    return document.body.dataset.authorized==='true'&&workspace&&!workspace.querySelector('.loading');
  },{timeout:8000}).catch(()=>{});
  await page.waitForTimeout(150);
};
// Tabs through a freshly loaded page and records where focus lands and whether it shows.
const collectFocusTrail=async(page,limit=24)=>{
  const trail=[];
  for(let step=0;step<limit;step++){
    await page.keyboard.press('Tab');
    const info=await page.evaluate(()=>{
      const element=document.activeElement;
      if(!element||element===document.body)return null;
      const style=getComputedStyle(element);
      const path=[];let node=element;
      while(node&&node!==document.body){const parent=node.parentElement;path.unshift(node.tagName.toLowerCase()+'['+(parent?Array.prototype.indexOf.call(parent.children,node):0)+']');node=parent;}
      return {tag:element.tagName.toLowerCase(),class:String(element.className||'').slice(0,44),path:path.join('>'),outline:style.outlineStyle!=='none'&&parseFloat(style.outlineWidth)>0,width:style.outlineWidth,text:(element.textContent||'').trim().slice(0,20)};
    });
    if(!info)break;
    // Hitting the same element again means focus moved to browser chrome and back.
    if(trail.length&&trail[trail.length-1].path===info.path)break;
    trail.push(info);
  }
  await page.evaluate(values=>{globalThis.__focusTrail=values;},trail);
};

// Closes the reader option sheet (mobile) or dropdown (desktop), then returns to the catalog.
const leaveReader=async page=>{
  const close=page.locator('.conversation-option-list .options-close');
  if(await close.count()&&await close.first().isVisible())await close.first().click().catch(()=>{});
  await page.waitForTimeout(200);
  const back=page.locator('.mobile-back');
  if(await back.count()&&await back.first().isVisible())await back.first().click().catch(()=>{});
  await page.waitForTimeout(300);
};
const emptyStates=[
  {name:'first-run-integration',go:async page=>{await page.goto(viewUrl('integration'));await page.waitForTimeout(800);}},
  {name:'first-run-add-project',go:async page=>{
    const input=page.locator('.sharing-empty .sharing-add-form input');
    const firstRunDir=firstRuns.find(([width])=>width===(page.viewportSize()?.width||1440))[1];
    if(await input.count()){await input.fill(firstRunDir);await page.locator('.sharing-empty .sharing-add-form [type=submit]').click();await page.waitForTimeout(1400);}}},
  {name:'first-run-library',go:async page=>{await page.goto(viewUrl('library'));await page.waitForTimeout(1000);}},
  {name:'first-run-settings',go:async page=>{await page.goto(viewUrl('settings'));await page.waitForTimeout(900);}},
];
const states=[
  {name:'integration',go:async page=>{await page.goto(viewUrl('integration'));await page.waitForTimeout(500);}},
  {name:'integration-temp-expanded',go:async page=>{const fold=page.locator('.sharing-fold summary');if(await fold.count()){await fold.click();await page.waitForTimeout(300);}}},
  {name:'integration-add-project',go:async page=>{const summary=page.locator('.sharing-add summary');if(await summary.count()){await summary.click();await page.waitForTimeout(300);}}},
  {name:'integration-add-project-invalid',go:async page=>{
    const summary=page.locator('.sharing-add summary');if(await summary.count()&&!(await page.locator('.sharing-add').evaluate(element=>element.open))){await summary.click();await page.waitForTimeout(250);}
    const submit=page.locator('.sharing-add-form [type=submit]');if(await submit.count()){await submit.click();await page.waitForTimeout(300);}}},
  {name:'integration-add-project-success',go:async page=>{
    const summary=page.locator('.sharing-add summary');if(await summary.count()&&!(await page.locator('.sharing-add').evaluate(element=>element.open))){await summary.click();await page.waitForTimeout(250);}
    const third=thirds.find(([width])=>width===(page.viewportSize()?.width||1440))[1];
    const input=page.locator('.sharing-add-form input[name="project-root"]');if(await input.count()){await input.fill(third);await page.locator('.sharing-add-form [type=submit]').click();await page.waitForTimeout(1200);}}},
  {name:'integration-project-filter',go:async page=>{
    const search=page.locator('#project-search');if(await search.count()){await search.fill('第二个');await page.waitForTimeout(300);}}},
  {name:'integration-project-filter-empty',go:async page=>{
    const search=page.locator('#project-search');if(await search.count()){await search.fill('没有这个项目 zz');await page.waitForTimeout(300);}}},
  {name:'integration-keyboard',go:async page=>{
    const search=page.locator('#project-search');if(await search.count()){await search.fill('');await page.waitForTimeout(300);}
    const rows=page.locator('.sharing-list .sharing-project');
    if(await rows.count()>1){
      await rows.first().focus();
      const before=await page.evaluate(()=>(document.activeElement?.querySelector('.sharing-project-name')?.textContent||'').trim());
      await page.keyboard.press('ArrowDown');await page.waitForTimeout(120);
      const after=await page.evaluate(()=>(document.activeElement?.querySelector('.sharing-project-name')?.textContent||'').trim());
      await page.keyboard.press('ArrowUp');await page.waitForTimeout(120);
      const back=await page.evaluate(()=>(document.activeElement?.querySelector('.sharing-project-name')?.textContent||'').trim());
      await page.evaluate(values=>{globalThis.__keys=values;},{before,after,back});
    }}},
  {name:'integration-search-escape',go:async page=>{
    const search=page.locator('#project-search');if(await search.count()){await search.fill('zz');await page.waitForTimeout(250);await search.press('Escape');await page.waitForTimeout(250);}}}, 
  {name:'integration-add-project-focus',go:async page=>{
    await page.goto(viewUrl('integration'));await page.waitForTimeout(700);
    const summary=page.locator('.sharing-add summary');
    if(await summary.count()){
      await summary.first().focus();
      await page.keyboard.press('Enter');
      await page.waitForTimeout(350);
      const opened=await page.evaluate(()=>({open:Boolean(document.querySelector('.sharing-add')?.open),focused:document.activeElement?.getAttribute('name')||document.activeElement?.tagName.toLowerCase()}));
      await page.keyboard.press('Escape');
      await page.waitForTimeout(300);
      const closed=await page.evaluate(()=>({open:Boolean(document.querySelector('.sharing-add')?.open),focused:document.activeElement===document.querySelector('.sharing-add summary')}));
      await page.keyboard.press('Enter');
      await page.waitForTimeout(300);
      const cancel=page.getByRole('button',{name:'取消'});
      let cancelled=null;
      if(await cancel.count()){
        await cancel.first().click();
        await page.waitForTimeout(300);
        cancelled=await page.evaluate(()=>({open:Boolean(document.querySelector('.sharing-add')?.open),focused:document.activeElement===document.querySelector('.sharing-add summary')}));
      }
      await page.evaluate(values=>{globalThis.__addFocus=values;},{opened,closed,cancelled});
    }}},
  {name:'integration-add-project-nonexistent',go:async page=>{
    await page.goto(viewUrl('integration'));await page.waitForTimeout(700);
    const summary=page.locator('.sharing-add summary');if(await summary.count()&&!(await page.locator('.sharing-add').evaluate(element=>element.open))){await summary.click();await page.waitForTimeout(250);}
    const input=page.locator('.sharing-add-form input[name="project-root"]');
    if(await input.count()){
      await input.fill(join(root,'不存在的项目目录'));
      await page.locator('.sharing-add-form [type=submit]').click();
      await page.waitForTimeout(900);
    }}},
  {name:'integration-add-project-duplicate',go:async page=>{
    await page.goto(viewUrl('integration'));await page.waitForTimeout(700);
    const summary=page.locator('.sharing-add summary');if(await summary.count()&&!(await page.locator('.sharing-add').evaluate(element=>element.open))){await summary.click();await page.waitForTimeout(250);}
    const input=page.locator('.sharing-add-form input[name="project-root"]');
    if(await input.count()){
      await input.fill(normalA);
      await page.locator('.sharing-add-form [type=submit]').click();
      await page.waitForTimeout(1200);
    }}},
  {name:'integration-add-project-enter',go:async page=>{
    await page.goto(viewUrl('integration'));await page.waitForTimeout(700);
    const summary=page.locator('.sharing-add summary');if(await summary.count()&&!(await page.locator('.sharing-add').evaluate(element=>element.open))){await summary.click();await page.waitForTimeout(250);}
    const input=page.locator('.sharing-add-form input[name="project-root"]');
    if(await input.count()){await input.fill(join(root,'键盘提交校验'));await input.press('Enter');await page.waitForTimeout(900);}}},
  {name:'integration-partial-failure',go:async page=>{
    // Block the project's Codex hook file so one client fails with EACCES.
    rmSync(join(normalA,'.codex'),{recursive:true,force:true});
    mkdirSync(join(normalA,'.codex'),{recursive:true});chmodSync(join(normalA,'.codex'),0o500);
    await page.goto(viewUrl('integration'));
    // Let any cached client status expire before asking for a fresh read.
    await page.waitForTimeout((page.viewportSize()?.width||1440)===1440?800:5400);
    const row=page.locator('.sharing-list .sharing-project').filter({hasText:'示例项目'}).first();
    if(await row.count()){await row.click();await page.waitForTimeout(700);}
    const recheck=page.locator('.sharing-recheck');
    if(await recheck.count()&&!await recheck.isDisabled()){await recheck.click();await page.waitForTimeout(900);}
    const primary=page.locator('.sharing-primary');
    if(await primary.count()){
      const label=(await primary.textContent()||'').trim();
      if(label==='一键连上常用工具')await primary.click();
    }
    await page.waitForFunction(()=>{const button=document.querySelector('.sharing-primary');return button&&/重试未完成的连接/.test(button.textContent||'')&&button.getAttribute('aria-busy')==='false';},{timeout:20000}).catch(()=>{});
    await page.waitForTimeout(500);}},
  {name:'integration-retry',go:async page=>{
    chmodSync(join(normalA,'.codex'),0o700);rmSync(join(normalA,'.codex'),{recursive:true,force:true});
    const primary=page.locator('.sharing-primary');
    if(await primary.count()&&/重试未完成的连接/.test((await primary.textContent()||'').trim())){await primary.click();}
    await page.waitForFunction(()=>{const button=document.querySelector('.sharing-primary');return button&&/去看看对话记录/.test(button.textContent||'')&&button.getAttribute('aria-busy')==='false';},{timeout:20000}).catch(()=>{});
    await page.waitForTimeout(500);}},
  {name:'integration-share-flow',go:async page=>{
    const search=page.locator('#project-search');if(await search.count()){await search.fill('');await page.waitForTimeout(300);}
    const row=page.locator('.sharing-list .sharing-project').filter({hasText:'示例项目'}).first();if(await row.count()){await row.click();await page.waitForTimeout(400);}
    const primary=page.locator('.sharing-primary');
    if(await primary.count()){
      // Later viewports reuse the daemon, so the project may already be shared.
      const label=(await primary.textContent()||'').trim();
      if(label!=='去看看对话记录')await primary.click();
    }
    await page.waitForFunction(()=>{const button=document.querySelector('.sharing-primary');return button&&/去看看对话记录/.test(button.textContent||'')&&button.getAttribute('aria-busy')==='false';},{timeout:20000}).catch(()=>{});
    await page.waitForTimeout(400);}},
  {name:'integration-copy-prompt',go:async page=>{
    const copy=page.locator('.sharing-copy');if(await copy.count()&&await copy.isVisible()){await copy.click();await page.waitForTimeout(600);}}},
  {name:'integration-recheck',go:async page=>{
    const recheck=page.locator('.sharing-recheck');if(await recheck.count()){await recheck.click();await page.waitForTimeout(1200);}}},
  {name:'integration-share-read',go:async page=>{
    const primary=page.locator('.sharing-primary');if(await primary.count()){await primary.click();await page.waitForTimeout(1200);}}},
  {name:'library',go:async page=>{await page.goto(viewUrl('library'));await page.waitForTimeout(500);}},
  {name:'library-reader',go:async page=>{const row=page.locator('.session-open');if(await row.count()){await row.first().click();await page.waitForTimeout(500);}}},
  {name:'library-options',go:async page=>{const more=page.locator('.conversation-info summary');if(await more.count()){await more.click();await page.waitForTimeout(300);}}},
  {name:'library-options-keyboard',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(1000);
    const summary=page.locator('.conversation-info summary');
    if(await summary.count()){await summary.focus();await page.keyboard.press('Enter');await page.waitForTimeout(350);}
    const opened=await page.evaluate(()=>({open:Boolean(document.querySelector('.conversation-info')?.open),focusedInBody:Boolean(document.activeElement?.closest?.('.options-sheet'))}));
    await page.keyboard.press('Escape');await page.waitForTimeout(300);
    const closed=await page.evaluate(()=>({open:Boolean(document.querySelector('.conversation-info')?.open),focusedSummary:document.activeElement===document.querySelector('.conversation-info summary')}));
    await page.evaluate(values=>{globalThis.__optionsKeyboard=values;},{opened,closed});}},
  {name:'library-day-groups',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    // Yesterday's sessions sit beyond the first page now that recent fixtures grew;
    // keep paging until the older group is rendered (resilient to slow engines).
    for(let step=0;step<3;step++){
      const labels=await page.evaluate(()=>[...document.querySelectorAll('.day-label')].map(element=>(element.textContent||'').trim()));
      if(labels.includes('昨天'))break;
      const more=page.getByRole('button',{name:'加载更多会话'});
      if(!await more.count())break;
      await more.first().click().catch(()=>{});
      await page.waitForTimeout(1100);
    }}},
  {name:'library-quiet-fold',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    const summary=page.locator('.quiet-fold > summary');if(await summary.count()){await summary.focus();await page.keyboard.press('Enter');await page.waitForTimeout(350);}}},
  {name:'library-source-picker-keyboard',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    const trigger=page.locator('.source-picker-trigger');if(await trigger.count()){await trigger.focus();await page.keyboard.press('ArrowDown');await page.waitForTimeout(350);await page.keyboard.press('ArrowDown');await page.waitForTimeout(140);await page.keyboard.press('ArrowDown');await page.waitForTimeout(140);await page.keyboard.press('Enter');await page.waitForTimeout(900);}}},
  {name:'library-source-picker-escape',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    const trigger=page.locator('.source-picker-trigger');if(await trigger.count()){await trigger.focus();await page.keyboard.press('ArrowDown');await page.waitForTimeout(350);await page.keyboard.press('Escape');await page.waitForTimeout(350);}}},
  {name:'library-skeleton',go:async page=>{
    // Hold the session list request so the loading skeleton can be observed.
    await page.route('**/api/rpc',async route=>{
      let method='';try{method=route.request().postDataJSON()?.method||'';}catch{}
      if(method==='sessions.list')await new Promise(resolve=>setTimeout(resolve,1200));
      try{await route.continue();}catch{/* page may have navigated away while waiting */}
    });
    await page.goto(viewUrl('library'));
    const skeleton=await page.waitForFunction(()=>document.querySelectorAll('.session-skeleton .skeleton-row').length>=3,{timeout:5000}).then(()=>true).catch(()=>false);
    const during=await page.evaluate(()=>({rows:document.querySelectorAll('.session-item').length,skeleton:document.querySelectorAll('.session-skeleton .skeleton-row').length,hidden:document.querySelector('.session-skeleton')?.getAttribute('aria-hidden')}));
    if(skeleton)await page.screenshot({path:join(auditDir,'library-skeleton-loading-'+page.viewportSize().width+'.png')});
    await page.waitForFunction(()=>document.querySelectorAll('.session-item').length>0||!document.querySelector('.session-skeleton'),{timeout:9000}).catch(()=>{});
    await page.unroute('**/api/rpc');
    await page.waitForTimeout(800);
    const after=await page.evaluate(()=>({skeleton:document.querySelectorAll('.session-skeleton').length,rows:document.querySelectorAll('.session-item').length}));
    await page.evaluate(values=>{globalThis.__skeleton=values;},{skeleton,during,after});}},
  {name:'boot-error-recovery',go:async page=>{
    let failed=false;
    await page.route('**/api/rpc',async route=>{
      let method='';try{method=route.request().postDataJSON()?.method||'';}catch{}
      if(!failed&&method==='ui.summary'){failed=true;try{await route.abort('failed');}catch{}return;}
      try{await route.continue();}catch{}
    });
    await page.goto(viewUrl('library'));
    await page.waitForTimeout(900);
    await page.unroute('**/api/rpc');
    const before=await page.evaluate(()=>({error:Boolean(document.querySelector('.boot-error')),message:(document.querySelector('.boot-error [role="alert"]')?.textContent||'').trim()}));
    const retry=page.locator('.boot-error button');
    if(await retry.count()){await retry.first().click();await page.waitForTimeout(1200);}
    const after=await page.evaluate(()=>({error:Boolean(document.querySelector('.boot-error')),rows:document.querySelectorAll('.session-item').length,focused:document.activeElement?.id||''}));
    await page.evaluate(values=>{globalThis.__bootRecovery=values;},{before,after});}},
  {name:'library-error-recovery',go:async page=>{
    let failed=false;
    await page.route('**/api/rpc',async route=>{
      let method='';try{method=route.request().postDataJSON()?.method||'';}catch{}
      if(!failed&&method==='sessions.list'){failed=true;try{await route.fulfill({status:500,contentType:'application/json',body:JSON.stringify({error:'FAILED',message:'会话列表暂时不可用'})});}catch{}return;}
      try{await route.continue();}catch{}
    });
    await page.goto(viewUrl('library'));
    await page.waitForTimeout(1000);
    await page.unroute('**/api/rpc');
    const before=await page.evaluate(()=>({error:Boolean(document.querySelector('.catalog-error')),retry:Boolean(document.querySelector('.catalog-error button')),detailError:Boolean(document.querySelector('#detail .read-error'))}));
    const retry=page.locator('.catalog-error button');
    if(await retry.count()){await retry.first().click();await page.waitForTimeout(1200);}
    const after=await page.evaluate(()=>({error:Boolean(document.querySelector('.catalog-error')),rows:document.querySelectorAll('.session-item').length,focused:document.activeElement?.className||'',activeTag:document.activeElement?.tagName||''}));
    await page.evaluate(values=>{globalThis.__libraryRecovery=values;},{before,after});}},
  {name:'settings-error-recovery',go:async page=>{
    const seen=[];
    await page.route('**/api/rpc',async route=>{
      let method='';try{method=route.request().postDataJSON()?.method||'';}catch{}
      seen.push(method);
      if(method==='sync.status'){try{await route.fulfill({status:500,contentType:'application/json',body:JSON.stringify({error:'FAILED',message:'来源状态暂时不可用'})});}catch{}return;}
      try{await route.continue();}catch{}
    });
    await page.goto(viewUrl('settings'));
    // Status refreshes can arrive from the live stream; keep failing them all
    // until the panel is visible so the capture cannot race a later success.
    await page.waitForFunction(()=>Boolean(document.querySelector('.settings-error:not([hidden])')),undefined,{timeout:9000}).catch(()=>{});
    const before=await page.evaluate(()=>({error:Boolean(document.querySelector('.settings-error:not([hidden])')),retry:Boolean(document.querySelector('.settings-error button')),text:(document.querySelector('.settings-error')?.textContent||'').trim().slice(0,60)}));
    await page.unroute('**/api/rpc');
    const retry=page.locator('.settings-error button');
    if(await retry.count()){await retry.first().click();await page.waitForTimeout(1400);}
    const after=await page.evaluate(()=>({error:Boolean(document.querySelector('.settings-error:not([hidden])')),rows:document.querySelectorAll('.source-row').length,focused:document.activeElement?.id||document.activeElement?.className||''}));
    await page.evaluate(values=>{globalThis.__settingsRecovery=values;},{before,after,seen});}},
  {name:'route-invalid-view',go:async page=>{await page.goto(new URL('/?view=nope#'+currentAccess,currentOrigin).href);await page.waitForTimeout(900);}},
  {name:'route-invalid-source',go:async page=>{await page.goto(viewUrl('library')+'&source=bogus');await page.waitForTimeout(1000);}},
  {name:'route-invalid-uid',go:async page=>{await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('missing:session'));await page.waitForTimeout(1000);}},
  {name:'route-invalid-q',go:async page=>{await page.goto(viewUrl('library')+'&q='+'x'.repeat(400));await page.waitForTimeout(900);}},
  {name:'library-search-too-short',go:async page=>{await page.goto(viewUrl('library')+'&q=ab');await page.waitForTimeout(900);}},
  {name:'library-search-rapid',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    const input=page.locator('#session-search');
    if(await input.count()){
      await input.fill('ab');await page.waitForTimeout(80);
      await input.fill('登录流程');await page.waitForTimeout(1000);
    }}},
  {name:'library-copy-rapid',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    const copy=page.locator('.session-copy');
    if(await copy.count()){await copy.first().click();await copy.first().click();await page.waitForTimeout(500);}}},
  {name:'library-filter-empty-combo',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    const picker=page.locator('#home-project');
    const options=await page.evaluate(()=>[...document.querySelectorAll('#home-project option')].map(option=>option.textContent));
    const longProjectIndex=options.findIndex(text=>(text||'').includes('并且这里还有第二层'));
    if(await picker.count()&&longProjectIndex>=0){await picker.selectOption({index:longProjectIndex});await page.waitForTimeout(900);}
    const trigger=page.locator('.source-picker-trigger');
    if(await trigger.count()){await trigger.click();await page.waitForTimeout(350);}
    const option=page.locator('.source-picker-option').filter({hasText:'DSH'}).first();
    if(await option.count()){await option.click();await page.waitForTimeout(1000);}
    const empty=await page.evaluate(()=>({
      catalog:(document.querySelector('#catalog .catalog-empty')?.textContent||'').trim(),
      detail:(document.querySelector('#detail .empty')?.textContent||'').replace(/\s+/g,' ').trim().slice(0,120),
      action:Boolean([...document.querySelectorAll('#detail button')].find(button=>/查看全部来源/.test(button.textContent||''))),
      error:Boolean(document.querySelector('.catalog-error'))
    }));
    await page.evaluate(values=>{globalThis.__filterEmpty=values;},empty);
    // Leave both filters clean so later states see the full catalog again.
    const clear=page.getByRole('button',{name:'查看全部项目'});
    if(await clear.count()){await clear.first().click();await page.waitForTimeout(900);}
    else{const pickerAgain=page.locator('#home-project');if(await pickerAgain.count()){await pickerAgain.selectOption('');await page.waitForTimeout(600);}}
  }},
  {name:'library-many-tools',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:tools')+'&native=tools');
    await page.waitForFunction(()=>document.querySelectorAll('#history .message').length>0,{timeout:10000}).catch(()=>{});
    const more=page.locator('.conversation-info summary');if(await more.count()){await more.click();await page.waitForTimeout(300);}
    const toggle=page.locator('.conversation-info .log-toggle input');
    if(await toggle.count()){
      if(!await toggle.isChecked())await toggle.check();
      await page.waitForFunction(()=>document.querySelectorAll('#history .message.tool').length>=8,{timeout:10000}).catch(()=>{});
      await page.waitForTimeout(300);
    }
    const close=page.locator('.conversation-info .options-close');if(await close.count()&&await close.isVisible())await close.click().catch(()=>{});
    await page.waitForTimeout(300);}},
  {name:'library-huge-token',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:huge')+'&native=huge');
    await page.waitForFunction(()=>document.querySelectorAll('#history .message').length>0,{timeout:10000}).catch(()=>{});
    // The reader paginates long bodies; load the full message before measuring.
    const more=page.getByRole('button',{name:'继续读取完整正文'});
    if(await more.count()){await more.first().click();await page.waitForTimeout(1200);}
    await page.waitForTimeout(400);}},
  {name:'library-search-title-only',go:async page=>{await page.goto(viewUrl('library')+'&q='+encodeURIComponent('项目讨论'));await page.waitForTimeout(1000);}},
  {name:'library-search-mixed',go:async page=>{await page.goto(viewUrl('library')+'&q='+encodeURIComponent('临时目录'));await page.waitForTimeout(1000);}},
  {name:'library-search-hits',go:async page=>{
    await leaveReader(page);
    const search=page.locator('#session-search');
    if(!await search.count()||!await search.isVisible()){await page.goto(viewUrl('library'));await page.waitForTimeout(500);}
    if(await search.count()){await search.waitFor({state:'visible'});await search.fill('登录流程');await page.waitForTimeout(1000);}}},
  {name:'library-search-empty',go:async page=>{
    await leaveReader(page);
    const search=page.locator('#session-search');if(await search.count()){await search.waitFor({state:'visible'});await search.fill('没有匹配的关键词zz');await page.waitForTimeout(900);}}},
  {name:'library-search-clear',go:async page=>{
    const clear=page.locator('.search-clear');if(await clear.count()&&await clear.isVisible()){await clear.click();await page.waitForTimeout(900);}}},
  {name:'library-source-picker',go:async page=>{
    const search=page.locator('#session-search');if(await search.count()&&await search.isVisible()){await search.fill('');await page.waitForTimeout(600);}
    const trigger=page.locator('.source-picker-trigger');if(await trigger.count()){await trigger.click();await page.waitForTimeout(350);}}},
  {name:'library-source-picker-empty',go:async page=>{
    const search=page.locator('.source-picker-search');if(await search.count()&&await search.isVisible()){await search.fill('zzz');await page.waitForTimeout(300);}}},
  {name:'library-source-picker-select',go:async page=>{
    const search=page.locator('.source-picker-search');if(await search.count()&&await search.isVisible()){await search.fill('');await page.waitForTimeout(250);}
    const option=page.locator('.source-picker-option[data-source="codex"]');if(await option.count()){await option.click();await page.waitForTimeout(900);}}},
  {name:'library-pagination',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(500);
    const before=await page.locator('.session-item').count();
    const more=page.getByRole('button',{name:'加载更多会话'});if(await more.count()){await more.click();await page.waitForTimeout(800);}
    const after=await page.locator('.session-item').count();
    await page.evaluate(values=>{globalThis.__pagination=values;},{before,after});}},
  {name:'library-pagination-keyboard',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(500);
    const more=page.getByRole('button',{name:'加载更多会话'});
    if(await more.count()){await more.focus();await page.keyboard.press('Enter');await page.waitForTimeout(900);}}},
  {name:'library-copy-toast',go:async page=>{
    const copy=page.locator('.session-copy');if(await copy.count()){await copy.first().click();await page.waitForTimeout(500);}}},
  {name:'library-deeplink-with-search',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('dsh:temp')+'&native=temp&q='+encodeURIComponent('临时目录'));
    await page.waitForTimeout(1100);}},
  {name:'library-filters-persist',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    const picker=page.locator('#home-project');
    const options=await page.evaluate(()=>[...document.querySelectorAll('#home-project option')].map(option=>option.textContent));
    const index=options.findIndex(text=>(text||'').includes('示例项目'));
    if(await picker.count()&&index>=0){await picker.selectOption({index});await page.waitForTimeout(800);}
    const trigger=page.locator('.source-picker-trigger');
    if(await trigger.count()){await trigger.click();await page.waitForTimeout(300);}
    const option=page.locator('.source-picker-option[data-source="codex"]').first();
    if(await option.count()){await option.click();await page.waitForTimeout(900);}
    const search=page.locator('#session-search');
    if(await search.count()){await search.fill('登录流程');await page.waitForTimeout(1000);}
    const before=await page.evaluate(()=>({project:(document.querySelector('#home-project')?.value||''),source:(document.querySelector('.source-picker-label')?.textContent||'').trim(),query:(document.querySelector('#session-search')?.value||''),hits:document.querySelectorAll('.search-result').length,rows:document.querySelectorAll('.session-item').length}));
    const clear=page.locator('.search-clear');
    if(await clear.count()&&await clear.isVisible()){await clear.click();await page.waitForTimeout(900);}
    const after=await page.evaluate(()=>({project:(document.querySelector('#home-project')?.value||''),source:(document.querySelector('.source-picker-label')?.textContent||'').trim(),query:(document.querySelector('#session-search')?.value||''),rows:document.querySelectorAll('.session-item').length,url:location.search}));
    // Restore the shared project preference so later states see every project.
    if(await picker.count()){await picker.selectOption('');await page.waitForTimeout(700);}
    await page.evaluate(values=>{globalThis.__filters=values;},{before,after});}},
  {name:'library-deeplink',go:async page=>{await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('dsh:temp')+'&native=temp');await page.waitForTimeout(900);}},
  {name:'library-markdown-typography',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(1200);
    // Park the wide table mid-scroll so the screenshot shows the edge affordances.
    await page.evaluate(()=>{
      const history=document.querySelector('#history'),table=document.querySelector('.md-table');
      if(history&&table)history.scrollTop+=table.getBoundingClientRect().top-history.getBoundingClientRect().top-80;
      if(table)table.scrollLeft=50;
    });
    await page.waitForTimeout(400);}},
  {name:'library-markdown-images-view',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(1200);
    await page.evaluate(()=>{
      const history=document.querySelector('#history'),target=document.querySelector('.md-image');
      if(history&&target)history.scrollTop+=target.getBoundingClientRect().top-history.getBoundingClientRect().top-220;
    });
    await page.waitForTimeout(300);}},
  {name:'library-long-title',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:long-title')+'&native=long-title');await page.waitForTimeout(1000);}},
  {name:'integration-long-path-clamp',go:async page=>{
    await page.goto(viewUrl('integration'));await page.waitForTimeout(800);
    const row=page.locator('.sharing-list .sharing-project').filter({hasText:'并且这里还有第二层'}).first();
    if(await row.count()){await row.click();await page.waitForTimeout(700);}
    const path=await page.evaluate(()=>{const node=document.querySelector('.sharing-detail-path');if(!node)return null;const style=getComputedStyle(node);return {clamp:style.webkitLineClamp,title:node.getAttribute('title')||'',overflow:document.documentElement.scrollWidth>innerWidth+1};});
    await page.evaluate(values=>{globalThis.__pathClamp=values;},path);}},
  {name:'integration-long-project',go:async page=>{
    await page.goto(viewUrl('integration'));await page.waitForTimeout(800);
    const row=page.locator('.sharing-list .sharing-project').filter({hasText:'并且这里还有第二层'}).first();
    if(await row.count()){await row.click();await page.waitForTimeout(700);}}},
  {name:'library-reader-escape',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1200);
    const rows=page.locator('.session-open');
    if(await rows.count()>2){
      await rows.nth(1).click();
      await page.waitForFunction(()=>document.querySelector('#workspace')?.classList.contains('detail-open'),{timeout:6000}).catch(()=>{});
      await page.waitForTimeout(400);
      await page.keyboard.press('Escape');
      await page.waitForFunction(()=>!document.querySelector('#workspace')?.classList.contains('detail-open'),{timeout:5000}).catch(()=>{});
      await page.waitForTimeout(500);
    }
    const state=await page.evaluate(()=>{const selected=document.querySelector('.session-item.selected .session-open');return {detailOpen:Boolean(document.querySelector('#workspace')?.classList.contains('detail-open')),focused:document.activeElement===selected,catalogVisible:getComputedStyle(document.querySelector('#catalog')||document.body).display!=='none'};});
    await page.evaluate(values=>{globalThis.__escaped=values;},state);}},
  {name:'library-mobile-back-scroll',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    await page.evaluate(()=>{const list=document.querySelector('.session-list');if(list)list.scrollTop=320;});
    await page.waitForTimeout(250);
    const rows=page.locator('.session-open');
    if(await rows.count()>8){await rows.nth(8).click();await page.waitForTimeout(900);await page.keyboard.press('Escape');await page.waitForTimeout(700);}
    const state=await page.evaluate(()=>{
      const list=document.querySelector('.session-list'),selected=document.querySelector('.session-item.selected .session-open');
      const rect=selected?.getBoundingClientRect(),catalog=document.querySelector('#catalog')?.getBoundingClientRect();
      return {scrollTop:list?.scrollTop||0,detailOpen:Boolean(document.querySelector('#workspace')?.classList.contains('detail-open')),focused:document.activeElement===selected,visible:Boolean(rect&&catalog&&rect.top>=catalog.top-1&&rect.bottom<=catalog.bottom+1)};
    });
    await page.evaluate(values=>{globalThis.__backScroll=values;},state);}},
  {name:'library-mobile-back',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(900);
    const back=page.locator('.mobile-back');
    if(await back.count()&&await back.isVisible()){await back.first().click();await page.waitForTimeout(500);}}},
  {name:'library-reload-session',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(1000);
    const more=page.locator('.conversation-info summary');if(await more.count()){await more.click();await page.waitForTimeout(300);}
    const reload=page.getByRole('button',{name:'重新读取记录'});
    if(await reload.count()){await reload.first().click();await page.waitForTimeout(1200);}
    const close=page.locator('.conversation-info .options-close');if(await close.count()&&await close.isVisible())await close.click().catch(()=>{});}},
  {name:'library-handoff-fallback',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(1000);
    // Reject only inside this state; keep the original to restore afterwards.
    await page.evaluate(()=>{const clipboard=navigator.clipboard;clipboard.__originalWriteText=clipboard.writeText;clipboard.writeText=()=>Promise.reject(new Error('denied'));});
    const copy=page.locator('.continuation-bar .button.primary');
    if(await copy.count()){await copy.first().click();await page.waitForTimeout(1200);}
    const denied=await page.evaluate(()=>({textarea:(()=>{const box=document.querySelector('.continuation-bar textarea');return box&&!box.hidden?{focused:document.activeElement===box,selected:(box.selectionEnd-box.selectionStart)>0,length:box.value.length}:null;})(),state:document.querySelector('.continuation-feedback')?.dataset.state||'',message:(document.querySelector('.continuation-feedback')?.textContent||'').trim()}));
    // Restore the clipboard and retry: the fallback must recover cleanly.
    await page.evaluate(()=>{const clipboard=navigator.clipboard;if(clipboard.__originalWriteText)clipboard.writeText=clipboard.__originalWriteText;delete clipboard.__originalWriteText;});
    if(await copy.count()){await copy.first().click();await page.waitForTimeout(900);}
    const recovered=await page.evaluate(()=>({state:document.querySelector('.continuation-feedback')?.dataset.state||'',message:(document.querySelector('.continuation-feedback')?.textContent||'').trim(),button:(document.querySelector('.continuation-bar .button.primary')?.textContent||'').trim()}));
    await page.evaluate(values=>{globalThis.__handoffFallback=values;},{denied,recovered});
  }},
  {name:'shortcut-k-dialog',go:async page=>{
    await page.goto(viewUrl('settings'));await page.waitForTimeout(800);
    const help=page.getByRole('button',{name:'打开使用帮助'});
    if(await help.count()){await help.first().click();await page.waitForTimeout(500);}
    await page.keyboard.press('Control+k');await page.waitForTimeout(500);}},
  {name:'library-pagination-exhausted',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    for(let step=0;step<4;step++){
      const more=page.getByRole('button',{name:'加载更多会话'});
      if(!await more.count())break;
      await more.first().click();
      await page.waitForTimeout(900);
    }}},
  {name:'library-tool-logs-persist',go:async page=>{
    const url=viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0';
    await page.goto(url);await page.waitForTimeout(1000);
    const more=page.locator('.conversation-info summary');if(await more.count()){await more.click();await page.waitForTimeout(250);}
    const toggle=page.locator('.conversation-info .log-toggle input');
    if(await toggle.count()&&!await toggle.isChecked()){await toggle.check();await page.waitForFunction(()=>document.querySelectorAll('#history .message.tool').length>0,undefined,{timeout:8000}).catch(()=>{});}
    const close=page.locator('.conversation-info .options-close');if(await close.count()&&await close.isVisible())await close.click().catch(()=>{});
    // Reload in a fresh document; the preference must survive.
    await page.goto(url);await page.waitForTimeout(1100);
    const reopen=page.locator('.conversation-info summary');if(await reopen.count()){await reopen.click();await page.waitForTimeout(300);}
    const restored=await page.evaluate(()=>({checked:Boolean(document.querySelector('.conversation-info .log-toggle input')?.checked),tools:document.querySelectorAll('#history .message.tool').length}));
    await page.evaluate(values=>{globalThis.__toolPersist=values;},restored);}},
  {name:'visual-consistency',go:async page=>{
    const collected=[];
    for(const view of ['integration','library','settings']){
      await page.goto(viewUrl(view));await page.waitForTimeout(900);
      const data=await page.evaluate(()=>{
        const styleValue=value=>Math.round(parseFloat(value)*10)/10;
        const icons=[...document.querySelectorAll('svg')].filter(svg=>svg.getBoundingClientRect().width>0&&!svg.closest('.brand')&&!svg.closest('.empty-symbol')).map(svg=>{const style=getComputedStyle(svg);const rect=svg.getBoundingClientRect();return {stroke:style.strokeWidth,fill:style.fill,width:Math.round(rect.width),height:Math.round(rect.height)};});
        const radii=[...document.querySelectorAll('button,.chip,.search-result,.empty-symbol,.search-field,.source-picker-trigger')].filter(element=>element.getBoundingClientRect().width>0).map(element=>({value:styleValue(getComputedStyle(element).borderTopLeftRadius),tag:element.tagName.toLowerCase(),className:String(element.className||'').slice(0,40)}));
        const h1=document.querySelector('h1');
        const chips=[...document.querySelectorAll('.chip')].filter(element=>element.getBoundingClientRect().width>0).map(element=>Math.round(element.getBoundingClientRect().height));
        return {h1:h1?{size:styleValue(getComputedStyle(h1).fontSize),weight:getComputedStyle(h1).fontWeight}:null,icons,radii,chips};
      });
      collected.push({view,...data});
    }
    await page.evaluate(values=>{globalThis.__visual=values;},collected);}},
  {name:'library-reader-scroll-region',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('dsh:long')+'&native=long');await page.waitForTimeout(1200);}},
  {name:'library-swipe-back',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    const rows=page.locator('.session-open');
    if(await rows.count()>1){await rows.nth(1).click();await page.waitForTimeout(900);}
    const result=await page.evaluate(()=>{
      const workspace=document.querySelector('#workspace');
      const detail=document.querySelector('#detail');
      if(!workspace?.classList.contains('detail-open')||!detail)return {opened:false};
      const fire=(type,x,y)=>detail.dispatchEvent(new PointerEvent(type,{bubbles:true,clientX:x,clientY:y,pointerId:1,pointerType:'touch',isPrimary:true}));
      fire('pointerdown',12,320);fire('pointermove',160,325);fire('pointerup',210,330);
      return {opened:true};
    });
    await page.waitForTimeout(500);
    const after=await page.evaluate(()=>({open:Boolean(document.querySelector('#workspace')?.classList.contains('detail-open')),catalogVisible:getComputedStyle(document.querySelector('#catalog')||document.body).display!=='none',focused:document.activeElement===document.querySelector('.session-item.selected .session-open')}));
    await page.evaluate(values=>{globalThis.__swipe=values;},{result,after});}},
  {name:'library-options-scrim-close',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(1000);
    const more=page.locator('.conversation-info summary');if(await more.count()){await more.click();await page.waitForTimeout(300);}
    await page.evaluate(()=>document.querySelector('.options-scrim')?.click());
    await page.waitForTimeout(400);}},
  {name:'library-tool-logs',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');
    // Wait for the first render before opening options, then for the toggled record.
    await page.waitForFunction(()=>document.querySelectorAll('#history .message').length>0,{timeout:10000}).catch(()=>{});
    const more=page.locator('.conversation-info summary');if(await more.count()){await more.click();await page.waitForTimeout(300);}
    const toggle=page.locator('.conversation-info .log-toggle input');
    if(await toggle.count()){
      if(!await toggle.isChecked())await toggle.check();
      await page.waitForFunction(()=>document.querySelectorAll('#history .message.tool').length>0,{timeout:8000}).catch(()=>{});
      await page.waitForTimeout(300);
    }
    const close=page.locator('.conversation-info .options-close');if(await close.count()&&await close.isVisible())await close.click().catch(()=>{});
    await page.waitForTimeout(200);}},
  {name:'library-search-dialog-error',go:async page=>{
    await page.route('**/api/rpc',async route=>{
      let method='';try{method=route.request().postDataJSON()?.method||'';}catch{}
      if(method==='sessions.search'){
        try{await route.fulfill({status:500,contentType:'application/json',body:JSON.stringify({error:'FAILED',message:'搜索暂时不可用，请稍后重试。'})});}catch{}
        return;
      }
      try{await route.continue();}catch{}
    });
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(1000);
    const more=page.locator('.conversation-info summary');if(await more.count()){await more.click();await page.waitForTimeout(250);}
    const open=page.getByRole('button',{name:'搜索这段会话'});if(await open.count()){await open.first().click();await page.waitForTimeout(400);}
    const query=page.locator('#dialog-body input[name="history-search"]');
    if(await query.count()){await query.fill('登录流程');await page.getByRole('button',{name:'搜索',exact:true}).click();await page.waitForTimeout(900);}
    const failed=await page.evaluate(()=>({open:Boolean(document.querySelector('#dialog')?.open),error:(document.querySelector('#dialog-body .form-error')?.textContent||'').trim(),role:document.querySelector('#dialog-body .form-error')?.getAttribute('role')||'',value:document.querySelector('#dialog-body input[name="history-search"]')?.value||'',focused:document.activeElement===document.querySelector('#dialog-body .form-error'),hits:document.querySelectorAll('.search-hit').length}));
    await page.unroute('**/api/rpc');
    const retry=page.getByRole('button',{name:'搜索',exact:true});
    if(await retry.count()){await retry.first().click();await page.waitForTimeout(1100);}
    const recovered=await page.evaluate(()=>({hits:document.querySelectorAll('.search-hit').length,error:Boolean(document.querySelector('#dialog-body .form-error'))}));
    await page.evaluate(values=>{globalThis.__searchError=values;},{failed,recovered});}},
  {name:'library-search-dialog-empty',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(1000);
    const more=page.locator('.conversation-info summary');if(await more.count()){await more.click();await page.waitForTimeout(250);}
    const open=page.getByRole('button',{name:'搜索这段会话'});if(await open.count()){await open.first().click();await page.waitForTimeout(400);}
    const query=page.locator('#dialog-body input[name="history-search"]');if(await query.count()){await query.fill('zzz不存在的关键词');await page.getByRole('button',{name:'搜索',exact:true}).click();await page.waitForTimeout(800);}}},
  {name:'library-search-context-view',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(1000);
    const more=page.locator('.conversation-info summary');if(await more.count()){await more.click();await page.waitForTimeout(250);}
    const open=page.getByRole('button',{name:'搜索这段会话'});if(await open.count()){await open.first().click();await page.waitForTimeout(400);}
    const query=page.locator('#dialog-body input[name="history-search"]');if(await query.count()){await query.fill('登录流程');await page.getByRole('button',{name:'搜索',exact:true}).click();await page.waitForTimeout(900);}
    const context=page.getByRole('button',{name:'查看上下文'});if(await context.count()){await context.first().click();await page.waitForTimeout(900);}}},
  {name:'library-search-hit-view',go:async page=>{
    await page.goto(viewUrl('library')+'&q='+encodeURIComponent('登录流程'));await page.waitForTimeout(1200);
    const hit=page.locator('.search-result');if(await hit.count()){await hit.first().click();await page.waitForTimeout(900);}}},
  {name:'library-search-context',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(1000);
    const more=page.locator('.conversation-info summary');if(await more.count()){await more.click();await page.waitForTimeout(250);}
    const open=page.getByRole('button',{name:'搜索这段会话'});if(await open.count()){await open.first().click();await page.waitForTimeout(400);}
    const query=page.locator('#dialog-body input[name="history-search"]');if(await query.count()){await query.fill('登录流程');await page.getByRole('button',{name:'搜索',exact:true}).click();await page.waitForTimeout(900);}
    const context=page.getByRole('button',{name:'查看上下文'});if(await context.count()){await context.first().click();await page.waitForTimeout(900);}
    const view=await page.evaluate(()=>{const dialog=document.querySelector('#dialog'),bar=dialog?.querySelector('.search-context-bar');return {open:Boolean(dialog?.open),title:(document.querySelector('#dialog-title')?.textContent||'').trim(),hasMessage:Boolean(dialog?.querySelector('.search-hit-context .message-body')),barPosition:bar?getComputedStyle(bar).position:'',back:Boolean(dialog?.querySelector('.search-context-bar button'))};});
    const back=page.getByRole('button',{name:'返回搜索结果'});
    if(await back.count()){await back.first().click();await page.waitForTimeout(600);}
    const returned=await page.evaluate(()=>({title:(document.querySelector('#dialog-title')?.textContent||'').trim(),value:document.querySelector('#dialog-body input[name="history-search"]')?.value||'',hits:document.querySelectorAll('#dialog-body .search-hit').length}));
    await page.keyboard.press('Escape');await page.waitForTimeout(300);
    const closed=await page.evaluate(()=>!document.querySelector('#dialog')?.open);
    await page.evaluate(values=>{globalThis.__context=values;},{view,returned,closed});}},
  {name:'library-search-hit-dialog',go:async page=>{
    await page.goto(viewUrl('library')+'&q='+encodeURIComponent('登录流程'));await page.waitForTimeout(1200);
    const hit=page.locator('.search-result');if(await hit.count()){await hit.first().click();await page.waitForTimeout(900);}
    const opened=await page.evaluate(()=>({open:Boolean(document.querySelector('#dialog')?.open),title:(document.querySelector('#dialog-title')?.textContent||'').trim(),hasMessage:Boolean(document.querySelector('#dialog-body .message-body'))}));
    await page.keyboard.press('Escape');await page.waitForTimeout(300);
    const closed=await page.evaluate(()=>!document.querySelector('#dialog')?.open);
    await page.evaluate(values=>{globalThis.__hitDialog=values;},{opened,closed});}},
  {name:'library-search-dialog',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(900);
    const more=page.locator('.conversation-info summary');if(await more.count()){await more.click();await page.waitForTimeout(250);}
    const open=page.getByRole('button',{name:'搜索这段会话'});if(await open.count()){await open.first().click();await page.waitForTimeout(400);}
    const query=page.locator('#dialog-body input[name="history-search"]');if(await query.count()){await query.fill('登录流程');await page.getByRole('button',{name:'搜索',exact:true}).click();await page.waitForTimeout(900);}}},
  {name:'library-handoff',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(900);
    const action=page.locator('.continuation-bar .button.primary');if(await action.count()){await action.click();await page.waitForTimeout(250);await page.waitForFunction(()=>document.querySelector('.continuation-feedback')?.dataset.state==='success',{timeout:9000}).catch(()=>{});}}},
  {name:'library-reader-scroll',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('dsh:long')+'&native=long');
    // Wait until the reader has settled at the newest message.
    // Wait for the long body to be laid out, then jump to the end and back to the top
    // so real scroll events fire (setting the same value again would not).
    const settled=await page.waitForFunction(()=>{const history=document.querySelector('#history');return Boolean(history&&history.scrollHeight>history.clientHeight+200);},{timeout:8000}).then(()=>true).catch(()=>false);
    await page.waitForTimeout(400);
    const before=await page.evaluate(()=>{const h=document.querySelector('#history'),button=document.querySelector('.history-latest');return h?{top:h.scrollTop,height:h.scrollHeight,client:h.clientHeight,gap:h.scrollHeight-h.scrollTop-h.clientHeight,initialHidden:Boolean(button?.hidden)}:null;});
    await page.evaluate(()=>{const history=document.querySelector('#history');if(history)history.scrollTop=0;});
    await page.waitForTimeout(350);
    const latest=page.locator('.history-latest');
    const visible=await latest.count()>0&&await latest.isVisible();
    if(visible)await latest.click().catch(()=>{});
    await page.waitForTimeout(700);
    const after=await page.evaluate(()=>{const history=document.querySelector('#history'),button=document.querySelector('.history-latest');return {nearBottom:history?history.scrollHeight-history.scrollTop-history.clientHeight<120:false,hidden:Boolean(button?.hidden)};});
    await page.evaluate(values=>{globalThis.__scroll=values;},{visible,...after,settled,before});}},
  {name:'connection-retry',go:async page=>{
    let aborted=false;
    await page.route('**/api/events',async route=>{
      if(!aborted){aborted=true;try{await route.abort('failed');}catch{}return;}
      try{await route.continue();}catch{}
    });
    await page.goto(viewUrl('library'));
    await page.waitForFunction(()=>/连接中断/.test(document.querySelector('#connection')?.textContent||''),{timeout:9000}).catch(()=>{});
    const dropped=await page.evaluate(()=>({text:(document.querySelector('#connection')?.textContent||'').trim(),state:document.querySelector('#connection')?.getAttribute('data-state')||''}));
    await page.unroute('**/api/events');
    await page.waitForFunction(()=>/已连接/.test(document.querySelector('#connection')?.textContent||''),{timeout:12000}).catch(()=>{});
    const recovered=await page.evaluate(()=>({text:(document.querySelector('#connection')?.textContent||'').trim(),state:document.querySelector('#connection')?.getAttribute('data-state')||''}));
    await page.evaluate(values=>{globalThis.__connection=values;},{dropped,recovered});}},
  {name:'toast-announce',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    const copy=page.locator('.session-copy');if(await copy.count()){await copy.first().click();await page.waitForTimeout(600);}
    const shown=await page.evaluate(()=>({announcer:(document.querySelector('#live-announcer')?.textContent||'').trim(),toastVisible:!document.querySelector('#toast')?.hidden,toastAriaHidden:document.querySelector('#toast')?.getAttribute('aria-hidden')}));
    await page.waitForTimeout(5400);
    const later=await page.evaluate(()=>({toastHidden:Boolean(document.querySelector('#toast')?.hidden),announcer:(document.querySelector('#live-announcer')?.textContent||'').trim()}));
    await page.evaluate(values=>{globalThis.__toastAnnounce=values;},{shown,later});}},
  {name:'copy-labels',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(1000);
    const rows=page.locator('.session-open');
    if(await rows.count()){await rows.first().click();await page.waitForTimeout(900);}
    const labels=await page.evaluate(()=>({
      reader:(document.querySelector('.reader-copy')?.textContent||'').trim(),
      handoff:(document.querySelector('.continuation-bar .button.primary')?.textContent||'').trim(),
      rowCopy:(document.querySelector('.session-item.selected .session-copy')?.getAttribute('aria-label')||''),
      pane:document.querySelector('.continuation-bar')?.getAttribute('aria-label')||''
    }));
    await page.evaluate(values=>{globalThis.__copyLabels=values;},labels);}},
  {name:'access-required-screen',go:async page=>{
    await page.context().clearCookies();
    await page.evaluate(()=>sessionStorage.clear()).catch(()=>{});
    await page.goto(currentOrigin+'/');
    await page.waitForTimeout(900);}},
  {name:'skip-link',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(900);
    // Activate the skip link directly: WebKit's default tabbing skips links.
    const probe=await page.evaluate(()=>{
      const link=document.querySelector('.skip-link');
      let fired=false;link?.addEventListener('click',()=>{fired=true;},{once:true});
      link?.click();
      const active=document.activeElement;
      return {fired,now:active?.tagName.toLowerCase()+':'+(active?.id||''),href:location.href};
    });
    await page.waitForTimeout(500);
    const after=await page.evaluate(()=>({tag:document.activeElement?.tagName.toLowerCase()||'',class:String(document.activeElement?.className||''),id:document.activeElement?.id||''}));
    await page.evaluate(values=>{globalThis.__skip=values;},{probe,after});}},
  {name:'library-code-copy-timeout',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(900);
    const copy=page.locator('.md-copy');if(await copy.count()){await copy.first().click();await page.waitForTimeout(3200);}}},
  {name:'library-copy-code',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('codex:0')+'&native=0');await page.waitForTimeout(900);
    const copy=page.locator('.md-copy');if(await copy.count()){await copy.first().click();await page.waitForTimeout(450);}}},
  {name:'library-lazy-body',go:async page=>{
    await page.goto(viewUrl('library')+'&uid='+encodeURIComponent('dsh:long')+'&native=long');await page.waitForTimeout(1200);
    const load=page.getByRole('button',{name:'继续读取完整正文'});
    const before=await load.count();
    const reads=[];
    // Bounded reads return a fixed chunk each click; keep going until the body is complete.
    for(let click=0;click<4&&await load.count();click++){
      const waiting=page.waitForResponse(response=>response.url().endsWith('/api/rpc')&&response.request().postDataJSON()?.method==='sessions.read',{timeout:8000}).catch(()=>null);
      await load.first().click().catch(()=>{});
      const response=await waiting;
      if(response){const data=await response.json().catch(()=>null);const event=data?.result?.events?.[0];reads.push({offset:response.request().postDataJSON()?.params?.offset,textLength:event?.text?.length,nextOffset:event?.next_offset});}
      await page.waitForTimeout(350);
    }
    const after=await load.count();
    await page.evaluate(values=>{
      const body=document.querySelector('.message.assistant .message-body');
      const rect=body?.getBoundingClientRect();
      const active=document.activeElement;
      globalThis.__lazy={...values,body:rect?[Math.round(rect.x),Math.round(rect.y),Math.round(rect.width),Math.round(rect.height)]:null,textLength:(body?.textContent||'').length,actions:[...document.querySelectorAll('.message-actions .button')].map(button=>button.textContent.trim()),html:(body?.innerHTML||'').slice(0,200),focus:{tag:active?.tagName.toLowerCase()||'',className:String(active?.className||'').slice(0,40),tabindex:active?.getAttribute?.('tabindex')||''}};
    },{before,after,reads});}},
  {name:'settings',go:async page=>{await page.goto(viewUrl('settings'));await page.waitForTimeout(500);}},
  {name:'settings-jobs',go:async page=>{
    const summary=page.locator('.jobs-disclosure summary');
    if(await summary.count()){await summary.click();await page.waitForTimeout(300);}
    await page.keyboard.press('Tab');await page.waitForTimeout(250);}},
  {name:'settings-source-error',go:async page=>{const summary=page.locator('.source-error:not([hidden]) summary');if(await summary.count()){await summary.first().click();await page.waitForTimeout(300);}}},
  {name:'settings-check-busy',go:async page=>{
    await page.goto(viewUrl('settings'));await page.waitForTimeout(800);
    const control=page.getByRole('button',{name:'立即检查所有来源'});
    if(await control.count()){await control.click();await page.waitForTimeout(90);}
    const busy=await page.evaluate(()=>({label:(document.querySelector('.settings-actions .button span:not([aria-hidden])')?.textContent||'').trim(),busy:document.querySelector('.settings-actions .button')?.getAttribute('aria-busy'),disabled:Boolean(document.querySelector('.settings-actions .button')?.disabled),feedback:(document.querySelector('.settings-feedback')?.textContent||'').trim()}));
    await page.waitForFunction(()=>{const button=document.querySelector('.settings-actions .button');return button&&button.getAttribute('aria-busy')!=='true'&&!button.disabled;},undefined,{timeout:12000}).catch(()=>{});
    const done=await page.evaluate(()=>({label:(document.querySelector('.settings-actions .button span:not([aria-hidden])')?.textContent||'').trim(),busy:document.querySelector('.settings-actions .button')?.getAttribute('aria-busy'),enabled:!document.querySelector('.settings-actions .button')?.disabled,feedback:(document.querySelector('.settings-feedback')?.textContent||'').trim(),state:document.querySelector('.settings-feedback')?.dataset.state||''}));
    await page.evaluate(values=>{globalThis.__checkBusy=values;},{busy,done});}},
  {name:'settings-check-action',go:async page=>{
    let control=page.getByRole('button',{name:'立即检查所有来源'});
    if(!await control.count()){await page.goto(viewUrl('settings'));await page.waitForTimeout(800);control=page.getByRole('button',{name:'立即检查所有来源'});}
    if(await control.count()){await control.click();await page.waitForTimeout(900);}}},
  {name:'settings-check-complete',go:async page=>{
    await page.goto(viewUrl('settings'));await page.waitForTimeout(900);
    const check=page.getByRole('button',{name:'立即检查所有来源'});if(await check.count()){await check.click();}
    await page.waitForFunction(()=>/已更新/.test(document.querySelector('.settings-feedback')?.textContent||''),{timeout:9000}).catch(()=>{});}},
  {name:'settings-help',go:async page=>{const button=page.getByRole('button',{name:'打开使用帮助'});if(await button.count()){await button.click();await page.waitForTimeout(400);}}},
  {name:'settings-help-content',go:async page=>{
    await page.goto(viewUrl('settings'));await page.waitForTimeout(700);
    const trigger=page.getByRole('button',{name:'打开使用帮助'});if(await trigger.count()){await trigger.click();await page.waitForTimeout(450);}}},
  {name:'shortcut-search',go:async page=>{
    await page.goto(viewUrl('settings'));await page.waitForTimeout(800);
    await page.keyboard.press('Control+k');await page.waitForTimeout(900);}},
  {name:'shortcut-session-arrows',go:async page=>{
    await page.goto(viewUrl('library'));
    await page.waitForFunction(()=>document.querySelectorAll('.session-open').length>2,{timeout:8000}).catch(()=>{});
    const rows=page.locator('.session-open');
    if(await rows.count()>2){
      const titles=await page.evaluate(()=>[...document.querySelectorAll('.session-open')].filter(link=>!link.closest('details:not([open])')).map(link=>(link.querySelector('.item-title')?.textContent||'').trim()));
      await rows.first().focus();
      await page.keyboard.press('ArrowDown');await page.waitForTimeout(140);
      const down=await page.evaluate(()=>(document.activeElement?.querySelector('.item-title')?.textContent||'').trim());
      await page.keyboard.press('End');await page.waitForTimeout(140);
      const end=await page.evaluate(()=>(document.activeElement?.querySelector('.item-title')?.textContent||'').trim());
      await page.keyboard.press('Home');await page.waitForTimeout(140);
      const home=await page.evaluate(()=>(document.activeElement?.querySelector('.item-title')?.textContent||'').trim());
      await page.evaluate(values=>{globalThis.__arrows=values;},{titles,down,end,home});
    }}},
  {name:'shortcut-enter',go:async page=>{
    await page.goto(viewUrl('library'));
    await page.waitForFunction(()=>document.querySelectorAll('.session-open').length>0,{timeout:8000}).catch(()=>{});
    const first=page.locator('.session-open').first();
    if(await first.count()){
      const title=(await first.locator('.item-title').textContent()||'').trim();
      await first.focus();await page.keyboard.press('Enter');await page.waitForTimeout(900);
      const opened=await page.evaluate(()=>({reader:(document.querySelector('.detail-title')?.textContent||'').trim(),detailOpen:Boolean(document.querySelector('#workspace')?.classList.contains('detail-open'))}));
      await page.evaluate(values=>{globalThis.__enter=values;},{title,...opened});
    }}},
  {name:'library-search-escape',go:async page=>{
    await page.goto(viewUrl('library'));await page.waitForTimeout(900);
    const search=page.locator('#session-search');
    if(await search.count()){await search.fill('登录');await page.waitForTimeout(900);await search.press('Escape');await page.waitForTimeout(800);}}},
  {name:'settings-help-trap',go:async page=>{
    await page.goto(viewUrl('settings'));await page.waitForTimeout(700);
    const trigger=page.getByRole('button',{name:'打开使用帮助'});if(await trigger.count()){await trigger.click();await page.waitForTimeout(450);}
    const trail=[];
    if(browserName!=='webkit'){
      for(let step=0;step<10;step++){
        await page.keyboard.press('Tab');
        trail.push(await page.evaluate(()=>{const dialog=document.querySelector('#dialog'),active=document.activeElement;return {inside:Boolean(dialog?.open&&dialog.contains(active)),tag:active?.tagName.toLowerCase()||'',label:String(active?.getAttribute?.('aria-label')||active?.textContent||'').trim().slice(0,20)};}));
      }
    }else{
      // Playwright WebKit tab order does not mirror Safari; verify the focus guard instead.
      await page.evaluate(()=>document.getElementById('settings')?.focus());
      await page.waitForTimeout(250);
      trail.push(await page.evaluate(()=>{const dialog=document.querySelector('#dialog'),active=document.activeElement;return {inside:Boolean(dialog?.open&&dialog.contains(active)),tag:active?.tagName.toLowerCase()||'',label:String(active?.getAttribute?.('aria-label')||active?.textContent||'').trim().slice(0,20)};}));
    }
    await page.keyboard.press('Escape');await page.waitForTimeout(350);
    const after=await page.evaluate(()=>{const dialog=document.querySelector('#dialog'),active=document.activeElement;return {open:Boolean(dialog?.open),focusedLabel:String(active?.textContent||'').trim().slice(0,24),isTrigger:Boolean(active&&/打开使用帮助/.test(active.textContent||''))};});
    await page.evaluate(values=>{globalThis.__dialogTrap=values;},{trail,after});}},
  {name:'settings-help-copy',go:async page=>{
    await page.goto(viewUrl('settings'));await page.waitForTimeout(700);
    const trigger=page.getByRole('button',{name:'打开使用帮助'});if(await trigger.count()){await trigger.click();await page.waitForTimeout(400);}
    const copy=page.locator('#dialog').getByRole('button',{name:'复制浏览器访问链接'});
    if(await copy.count()){await copy.click();await page.waitForTimeout(700);}}},
  {name:'settings-help-close-button',go:async page=>{
    await page.goto(viewUrl('settings'));await page.waitForTimeout(700);
    const trigger=page.getByRole('button',{name:'打开使用帮助'});if(await trigger.count()){await trigger.click();await page.waitForTimeout(400);}
    const close=page.locator('#dialog-close');if(await close.count()){await close.click();await page.waitForTimeout(300);}}},
  {name:'settings-help-backdrop',go:async page=>{
    await page.goto(viewUrl('settings'));await page.waitForTimeout(700);
    const trigger=page.getByRole('button',{name:'打开使用帮助'});if(await trigger.count()){await trigger.click();await page.waitForTimeout(400);}
    const box=await page.locator('#dialog').boundingBox();
    const point=(()=>{
      if(!box)return {x:20,y:20};
      const viewportHeight=page.viewportSize()?.height||900;
      const gaps=[{gap:box.x>10?box.x:0,x:Math.max(4,box.x/2),y:box.y+24},{gap:box.y>10?box.y:0,x:box.x+24,y:Math.max(4,box.y/2)},{gap:viewportHeight-(box.y+box.height)>10?viewportHeight-(box.y+box.height):0,x:box.x+24,y:box.y+box.height+12}];
      const spot=gaps.find(candidate=>candidate.gap)||gaps[0];
      return {x:spot.x,y:spot.y};
    })();
    const probe=await page.evaluate(({x,y})=>{const rect=document.querySelector('#dialog')?.getBoundingClientRect();const hit=document.elementFromPoint(x,y);return {box:rect?[Math.round(rect.x),Math.round(rect.y),Math.round(rect.width),Math.round(rect.height)]:null,hit:hit?hit.tagName.toLowerCase()+'.'+String(hit.className||'').slice(0,20):null};},{x:point.x,y:point.y});
    await page.mouse.click(point.x,point.y);await page.waitForTimeout(350);
    await page.evaluate(values=>{globalThis.__backdrop=values;},{...probe,point});}},
  {name:'settings-bottom',go:async page=>{
    await page.goto(viewUrl('settings'));await page.waitForTimeout(900);
    const about=page.locator('.settings-section').last();if(await about.count()){await about.scrollIntoViewIfNeeded();await page.waitForTimeout(300);}}},
  {name:'settings-folds-keyboard',go:async page=>{
    await page.goto(viewUrl('settings'));await page.waitForTimeout(700);
    let errorFocused=false,jobsFocused=false;
    const error=page.locator('.source-error:not([hidden]) > summary');
    if(await error.count()){await error.first().focus();await page.keyboard.press('Enter');await page.waitForTimeout(250);errorFocused=await page.evaluate(()=>document.activeElement===document.querySelector('.source-error:not([hidden]) > summary'));}
    const jobs=page.locator('.jobs-disclosure > summary');
    if(await jobs.count()){await jobs.focus();await page.keyboard.press('Enter');await page.waitForTimeout(250);jobsFocused=await page.evaluate(()=>document.activeElement===document.querySelector('.jobs-disclosure > summary'));}
    await page.evaluate(values=>{globalThis.__folds={...values,error:Boolean(document.querySelector('.source-error:not([hidden])')?.open),jobs:Boolean(document.querySelector('.jobs-disclosure')?.open)};},{errorFocused,jobsFocused});}},
  {name:'settings-long-source',go:async page=>{await page.goto(viewUrl('settings'));await page.waitForTimeout(900);}},
  {name:'settings-jobs-open-refresh',go:async page=>{
    await page.goto(viewUrl('settings'));await page.waitForTimeout(900);
    const jobs=page.locator('.jobs-disclosure > summary');
    if(await jobs.count()){await jobs.click();await page.waitForTimeout(250);}
    await page.waitForTimeout(2400);
    const before=await page.locator('.jobs-table tbody tr').count();
    const firstBefore=await page.evaluate(()=>document.querySelector('.jobs-table tbody tr')?.textContent||'');
    const changed=async()=>page.waitForFunction(values=>{
      const rows=document.querySelectorAll('.jobs-table tbody tr').length;
      const first=document.querySelector('.jobs-table tbody tr')?.textContent||'';
      return rows>values.rows||first!==values.first;
    },{rows:before,first:firstBefore},{timeout:9000}).then(()=>true).catch(()=>false);
    const clickCheck=async()=>{
      const check=page.getByRole('button',{name:'立即检查所有来源'});
      if(!await check.count())return;
      await page.waitForFunction(()=>{
        const button=[...document.querySelectorAll('button')].find(item=>/立即检查所有来源/.test(item.textContent||''));
        return !button||!button.disabled;
      },{timeout:9000}).catch(()=>{});
      await check.click().catch(()=>{});
    };
    await clickCheck();
    let observed=await changed(),attempts=0;
    // A previous check may still hold the ingest lock; retry until it drains.
    while(!observed&&attempts<4){
      attempts++;
      await page.waitForTimeout(5000);
      await clickCheck();
      observed=await changed();
    }
    await page.waitForTimeout(400);
    const after=await page.locator('.jobs-table tbody tr').count();
    const firstAfter=await page.evaluate(()=>document.querySelector('.jobs-table tbody tr')?.textContent||'');
    await page.evaluate(values=>{globalThis.__jobsRefresh={...values,open:Boolean(document.querySelector('.jobs-disclosure')?.open)};},{before,after,firstBefore,firstAfter});}},
  {name:'focus-integration',go:async page=>{await page.goto(viewUrl('integration'));await page.waitForTimeout(600);await collectFocusTrail(page);}},
  {name:'focus-library',go:async page=>{await page.goto(viewUrl('library'));await page.waitForTimeout(900);await collectFocusTrail(page);}},
  {name:'focus-settings',go:async page=>{await page.goto(viewUrl('settings'));await page.waitForTimeout(900);await collectFocusTrail(page);}},
  {name:'media-forced-integration',go:async page=>{await page.emulateMedia({forcedColors:'active'});await page.goto(viewUrl('integration'));await page.waitForTimeout(700);}},
  {name:'media-forced-library',go:async page=>{await page.emulateMedia({forcedColors:'active'});await page.goto(viewUrl('library'));await page.waitForTimeout(900);}},
  {name:'media-reduced',go:async page=>{await page.emulateMedia({forcedColors:null,reducedMotion:'reduce'});await page.goto(viewUrl('integration'));await page.waitForTimeout(700);}},
];

try{
  if(!emptyScenario){
  for(const kind of ['codex','dsh','zcode','claude']){
    await store.call('source.upsert',{id:kind,harness:kind,root_path:root});
    // Ten sessions per source fills the first catalog page and leaves a cursor
    // for the pagination state, and spans today/yesterday groups.
    for(let n=0;n<10;n++){
      const run=kind+n,uid=kind+':'+n,ts=new Date(Date.now()-(n<7?n*90*60e3:26*3600e3+n*60e3)).toISOString();
      await store.call('ingest.begin',{run,replace:true,session:{id:uid,source_id:kind,native_id:String(n),cwd:n%2===0?normalA:normalB,title:kind+' · 项目讨论 '+n,updated_at:ts}});
      await store.call('ingest.stage',{run,events:[
        {key:'q',part:'text',order:0,kind:'message.user',ts,text:n%3===0?'继续完善项目登录流程。':'检查会话记录页的分页与搜索。'},
        {key:'a',part:'text',order:1,kind:'message.assistant',ts,text:markdown},
        {key:'tool',part:'text',order:2,kind:'tool.result',ts,text:'**工具原文** <img src=x onerror=alert(1)>'},
      ]});
      await store.call('ingest.finish',{run,source_id:kind,stream:String(n),cursor:{offset:3}});
    }
  }
  await store.call('source.upsert',{id:'codex',harness:'codex',root_path:root});
  const tempRun='temp0',tempTs=new Date().toISOString();
  await store.call('ingest.begin',{run:tempRun,replace:true,session:{id:'dsh:temp',source_id:'dsh',native_id:'temp',cwd:temporary,title:'临时目录会话',updated_at:tempTs}});
  await store.call('ingest.stage',{run:tempRun,events:[{key:'q',part:'text',order:0,kind:'message.user',ts:tempTs,text:'临时目录测试。'}]});
  await store.call('ingest.finish',{run:tempRun,source_id:'dsh',stream:'temp',cursor:{offset:1}});
  // Untitled sessions fold into the quiet group below the day list.
  for(const [source,dir,n] of [['codex',normalA,0],['dsh',normalB,1]]){
    const ts=new Date(Date.now()-(n+2)*3600e3).toISOString();
    await store.call('ingest.begin',{run:source+'untitled'+n,replace:true,session:{id:source+':untitled-'+n,source_id:source,native_id:'untitled-'+n,cwd:dir,title:'',updated_at:ts}});
    await store.call('ingest.stage',{run:source+'untitled'+n,events:[{key:'q',part:'text',order:0,kind:'message.user',ts,text:'没有标题的会话。'}]});
    await store.call('ingest.finish',{run:source+'untitled'+n,source_id:source,stream:'untitled-'+n,cursor:{offset:1}});
  }
  // Extreme title plus a session inside the extreme project path.
  const longTitleTs=new Date(Date.now()+120e3).toISOString();
  await store.call('ingest.begin',{run:'longtitle0',replace:true,session:{id:'codex:long-title',source_id:'codex',native_id:'long-title',cwd:longProject,title:longTitle,updated_at:longTitleTs}});
  await store.call('ingest.stage',{run:'longtitle0',events:[
    {key:'q',part:'text',order:0,kind:'message.user',ts:longTitleTs,text:'看一下长标题的收束。'},
    {key:'a',part:'text',order:1,kind:'message.assistant',ts:longTitleTs,text:'长标题会话的正文。'},
  ]});
  await store.call('ingest.finish',{run:'longtitle0',source_id:'codex',stream:'long-title',cursor:{offset:2}});
  const longText='# 长正文会话\n\n'+Array.from({length:600},(_,index)=>'第 '+(index+1)+' 段：这段正文用于验证有界分页与继续读取完整正文的交互，保持每段长度稳定，便于核对分页边界。').join('\n');
  const longTs=new Date(Date.now()+60e3).toISOString();
  await store.call('ingest.begin',{run:'long0',replace:true,session:{id:'dsh:long',source_id:'dsh',native_id:'long',cwd:normalB,title:'长正文会话',updated_at:longTs}});
  await store.call('ingest.stage',{run:'long0',events:[
    {key:'q',part:'text',order:0,kind:'message.user',ts:longTs,text:'请分段阅读长正文。'},
    {key:'a',part:'text',order:1,kind:'message.assistant',ts:longTs,text:longText},
  ]});
  await store.call('ingest.finish',{run:'long0',source_id:'dsh',stream:'long',cursor:{offset:2}});
  // A session dominated by tool records exercises dense logs and long bodies.
  const toolTs=new Date(Date.now()-4*3600e3).toISOString();
  const toolEvents=[{key:'q',part:'text',order:0,kind:'message.user',ts:toolTs,text:'连续执行一组命令并读取长日志。'}];
  for(let index=0;index<30;index++)toolEvents.push({key:'t'+index,part:'text',order:index+1,kind:index%2?'tool.result':'tool.call',ts:toolTs,text:'工具记录 '+(index+1)+'：'+'输出行 '.repeat(12)});
  await store.call('ingest.begin',{run:'tools0',replace:true,session:{id:'codex:tools',source_id:'codex',native_id:'tools',cwd:normalA,title:'工具密集会话',updated_at:toolTs}});
  await store.call('ingest.stage',{run:'tools0',events:toolEvents});
  await store.call('ingest.finish',{run:'tools0',source_id:'codex',stream:'tools',cursor:{offset:31}});
  const hugeTs=new Date(Date.now()-5*3600e3).toISOString();
  await store.call('ingest.begin',{run:'huge0',replace:true,session:{id:'codex:huge',source_id:'codex',native_id:'huge',cwd:normalA,title:'超长无空格正文',updated_at:hugeTs}});
  await store.call('ingest.stage',{run:'huge0',events:[
    {key:'q',part:'text',order:0,kind:'message.user',ts:hugeTs,text:'看一下超长无空格内容能不能收束。'},
    {key:'a',part:'text',order:1,kind:'message.assistant',ts:hugeTs,text:'x'.repeat(12000)},
  ]});
  await store.call('ingest.finish',{run:'huge0',source_id:'codex',stream:'huge',cursor:{offset:2}});
  // Richer source health and a sync-job history so the settings folds are audited too.
  await store.call('source.status',{source_id:'codex',changed:true});
  await store.call('source.status',{source_id:'dsh',changed:true,error:'示例错误：读取源暂时不可用（audit fixture）。'});
  await store.call('source.status',{source_id:'zcode',changed:true});
  const longSourceId='claude-desktop-project-3p-with-a-very-long-identifier-7f4a9c2e1b8d';
  await store.call('source.upsert',{id:longSourceId,harness:'claude',root_path:root});
  await store.call('source.status',{source_id:longSourceId,changed:true});
  await store.call('jobs.start',{id:'fixture-job-1',source_id:'codex'});
  await new Promise(resolve=>setTimeout(resolve,150));
  await store.call('jobs.finish',{id:'fixture-job-1',stats:{sessions:8}});
  await store.call('jobs.start',{id:'fixture-job-2',source_id:'dsh'});
  await new Promise(resolve=>setTimeout(resolve,240));
  await store.call('jobs.finish',{id:'fixture-job-2',error:'示例失败（audit fixture）'});
  for(const dir of [normalA,normalB,longProject])await client.call('project.create',{root:dir,name:dir.split('/').at(-1)!});
  }
  const ui=await client.call('ui.start',{port:0});
  const origin=new URL(ui.url).origin,access=new URL(ui.url).hash.slice(1);
  currentOrigin=origin;currentAccess=access;
  const pageErrors=[],consoleErrors=[];
  let activeState='';
  // 640x450 is a 1280x900 window at 200% zoom (WCAG 1.4.10 reflow).
  const widths=[[1440,900],[640,450],[390,844],[320,680]].filter(([width])=>!onlyWidths.length||onlyWidths.includes(width));
  const plan=emptyScenario?emptyStates:(onlyStates.length?states.filter(state=>onlyStates.includes(state.name)):states);
  for(const [width,height] of widths){
    // WebKit/Firefox do not expose the clipboard read permission to Playwright.
    const context=await browser.newContext({viewport:{width,height},...(browserName==='chromium'?{permissions:['clipboard-read','clipboard-write']}:{})});
    const page=await context.newPage();
    page.setDefaultTimeout(8000);
    page.on('pageerror',error=>pageErrors.push(width+': '+error.message));
    page.on('console',message=>{
      if(message.type()!=='error')return;
      const text=message.text(),location=message.location();
      // Playwright injects a caret stylesheet for screenshots; WebKit's CSP refuses it.
      if(browserName!=='chromium'&&/Refused to apply a stylesheet.*style-src/.test(text))return;
      // The search dialog error state intentionally triggers one 500 from /api/rpc.
      if(activeState==='library-search-dialog-error'&&/Failed to load resource/.test(text)&&/\/api\/rpc/.test(String(location.url||'')))return;
      // The connection-retry state intentionally aborts one /api/events request.
      if(activeState==='connection-retry'&&/Failed to load resource/.test(text)&&/\/api\/events/.test(String(location.url||'')))return;
      // Add-project validation states intentionally trigger 400s from project.create.
      if(['integration-add-project-nonexistent','integration-add-project-duplicate','integration-add-project-enter'].includes(activeState)&&/status of 400/.test(text)&&/\/api\/rpc/.test(String(location.url||'')))return;
      // The unauthenticated screen intentionally gets one 401 from /api/session.
      if(activeState==='access-required-screen'&&/status of 401/.test(text)&&/\/api\/session/.test(String(location.url||'')))return;
      // Recovery states intentionally fail one RPC request.
      if(['boot-error-recovery','library-error-recovery','settings-error-recovery'].includes(activeState)&&/Failed to load resource|net::ERR_FAILED|ERR_FAILED/.test(text)&&/\/api\/rpc/.test(String(location.url||'')))return;
      // The partial-failure state intentionally triggers one 400 from /api/rpc.
      if(activeState==='integration-partial-failure'&&/Failed to load resource.*status of 400/.test(text)&&/\/api\/rpc/.test(String(location.url||'')))return;
      consoleErrors.push(width+': '+text+' @'+String(location.url||'')+':'+String(location.lineNumber||''));
    });
    // Establish the browser session first.
    await page.goto(origin+'/#'+access);await settle(page);
    for(const state of plan){
      activeState=state.name;
      const before=pageErrors.length+consoleErrors.length;
      let failure=null;
      try{await state.go(page);}catch(error){failure=error;}
      await settle(page);
      const result=await auditPage(page,{narrow:width<=700});
      const stateReport={name:state.name,width,issues:result.issues,meta:result.meta};
      if(failure){
        const debug=await page.evaluate(()=>{
          const describe=element=>{if(!element)return null;const style=getComputedStyle(element);const rect=element.getBoundingClientRect();return {tag:element.tagName.toLowerCase(),class:String(element.className||'').slice(0,40),display:style.display,visibility:style.visibility,opacity:style.opacity,rect:[Math.round(rect.x),Math.round(rect.y),Math.round(rect.width),Math.round(rect.height)]};};
          const chain=[];let current=document.querySelector('#session-search');
          while(current&&chain.length<8){chain.push(describe(current));current=current.parentElement;}
          const workspace=document.querySelector('#workspace');
          return {url:location.href,title:document.title,h1:document.querySelector('h1')?.textContent||'',workspace:describe(workspace),detailOpen:Boolean(workspace?.classList.contains('detail-open')),catalog:describe(document.querySelector('#catalog')),chain};
        });
        stateReport.issues.push({type:'state-error',severity:'hard',detail:String(failure.message||failure).split('\n')[0].slice(0,160)});
        stateReport.debug={...debug,stack:String(failure.stack||'').split('\n').slice(0,6)};
      }
      // Help content must name the real actions and every documented shortcut.
      if(state.name==='settings-help-content'&&!failure){
        const help=await page.evaluate(()=>({text:(document.querySelector('#dialog-body')?.textContent||'').replace(/\s+/g,' ').trim(),keys:[...document.querySelectorAll('#dialog-body .shortcut-list kbd')].map(element=>element.textContent.trim()),rows:document.querySelectorAll('#dialog-body .shortcut-list li').length,headings:document.querySelectorAll('#dialog-body .help-heading').length}));
        for(const phrase of ['三步用法','连接 AI 工具','对话与续聊','Antigravity','在任意页面搜索会话','打开选中的会话','新窗口直接说']){
          if(!help.text.includes(phrase))stateReport.issues.push({type:'help-content',severity:'hard',detail:'help is missing "'+phrase+'"'});
        }
        if(help.rows!==4||help.keys.length!==4)stateReport.issues.push({type:'help-content',severity:'hard',detail:'expected 4 shortcuts, found '+help.rows+' rows / '+help.keys.length+' keys'});
        if(help.keys[0]!=='⌘ K'&&help.keys[0]!=='Ctrl K')stateReport.issues.push({type:'help-content',severity:'hard',detail:'search shortcut shows "'+help.keys[0]+'"'});
        if(help.headings!==2)stateReport.issues.push({type:'help-content',severity:'hard',detail:'expected 2 help headings, found '+help.headings});
      }
      // The documented search shortcut works from any page.
      if(state.name==='shortcut-search'&&!failure){
        const search=await page.evaluate(()=>({view:new URLSearchParams(location.search).get('view'),focused:document.activeElement?.id==='session-search',heading:(document.querySelector('h1')?.textContent||'').trim()}));
        if(search.view!==null&&search.view!=='library')stateReport.issues.push({type:'shortcut',severity:'hard',detail:'search shortcut landed on view "'+search.view+'"'});
        if(!search.focused)stateReport.issues.push({type:'shortcut',severity:'hard',detail:'search field did not receive focus'});
        if(search.heading!=='对话与续聊')stateReport.issues.push({type:'shortcut',severity:'hard',detail:'page heading is "'+search.heading+'"'});
      }
      // Arrow keys walk the catalog rows and Enter opens the focused one.
      if(state.name==='shortcut-session-arrows'&&!failure){
        const arrows=await page.evaluate(()=>globalThis.__arrows);
        if(!arrows?.titles?.length)stateReport.issues.push({type:'shortcut',severity:'hard',detail:'catalog rows were not found'});
        else{
          if(arrows.down!==arrows.titles[1])stateReport.issues.push({type:'shortcut',severity:'hard',detail:'ArrowDown moved to "'+arrows.down+'"'});
          if(arrows.end!==arrows.titles[arrows.titles.length-1])stateReport.issues.push({type:'shortcut',severity:'hard',detail:'End moved to "'+arrows.end+'"'});
          if(arrows.home!==arrows.titles[0])stateReport.issues.push({type:'shortcut',severity:'hard',detail:'Home moved to "'+arrows.home+'"'});
        }
      }
      if(state.name==='shortcut-enter'&&!failure){
        const enter=await page.evaluate(()=>globalThis.__enter);
        if(!enter)stateReport.issues.push({type:'shortcut',severity:'hard',detail:'Enter state did not run'});
        else if(!enter.reader)stateReport.issues.push({type:'shortcut',severity:'hard',detail:'Enter opened a session but the reader title is empty'});
        else if(enter.title!==enter.reader)stateReport.issues.push({type:'shortcut',severity:'hard',detail:'Enter opened "'+enter.title+'" but reader shows "'+enter.reader+'"'});
      }
      // Escape clears the catalog search and restores the list.
      if(state.name==='library-search-escape'&&!failure){
        const escaped=await page.evaluate(()=>({value:document.querySelector('#session-search')?.value,rows:document.querySelectorAll('.session-item').length,url:location.search}));
        if(escaped.value!=='')stateReport.issues.push({type:'shortcut',severity:'hard',detail:'Escape left "'+escaped.value+'" in the search'});
        if(!escaped.rows)stateReport.issues.push({type:'shortcut',severity:'hard',detail:'Escape did not restore the catalog'});
        if(/[?&]q=/.test(escaped.url))stateReport.issues.push({type:'shortcut',severity:'hard',detail:'URL still carries q'});
      }
      // The help dialog traps Tab, closes on Escape and returns focus to its trigger.
      if(state.name==='settings-help-trap'&&!failure){
        const trap=await page.evaluate(()=>globalThis.__dialogTrap);
        stateReport.debug=trap;
        const escaped=trap?.trail?.filter(stop=>!stop.inside)||[];
        if(!trap?.trail?.length)stateReport.issues.push({type:'dialog-trap',severity:'hard',detail:'dialog trap state did not run'});
        if(escaped.length)stateReport.issues.push({type:'dialog-trap',severity:'hard',detail:(browserName==='webkit'?'focus guard failed:':'Tab left the dialog '+escaped.length+' times (')+escaped.map(stop=>stop.tag+'.'+stop.label).join(', ')+(browserName==='webkit'?')':'')});
        if(trap?.after?.open)stateReport.issues.push({type:'dialog-trap',severity:'hard',detail:'Escape did not close the help dialog'});
        if(!trap?.after?.isTrigger)stateReport.issues.push({type:'dialog-trap',severity:'hard',detail:'focus returned to "'+trap?.after?.focusedLabel+'" instead of the trigger'});
      }
      // Copying from inside the dialog must show feedback inside the dialog.
      if(state.name==='settings-help-copy'&&!failure){
        const copy=await page.evaluate(()=>{const dialog=document.querySelector('#dialog'),feedback=dialog?.querySelector('.dialog-feedback'),active=document.activeElement;return {open:Boolean(dialog?.open),feedback:(feedback?.textContent||'').trim(),inside:Boolean(dialog?.contains(active)),focused:active?.tagName.toLowerCase()+'.'+String(active?.className||'').slice(0,30)+'|'+(active?.textContent||'').trim().slice(0,16)};});
        if(!copy.open)stateReport.issues.push({type:'dialog-copy',severity:'hard',detail:'help dialog closed unexpectedly'});
        if(!copy.feedback)stateReport.issues.push({type:'dialog-copy',severity:'hard',detail:'copy action showed no in-dialog feedback'});
        const announced=await page.evaluate(()=>(document.querySelector('#live-announcer')?.textContent||'').trim());
        if(!announced)stateReport.issues.push({type:'dialog-copy',severity:'hard',detail:'copy feedback was not announced'});
        if(!copy.inside)stateReport.issues.push({type:'dialog-copy',severity:'hard',detail:'focus left the dialog after copying: '+copy.focused});
      }
      // Closing the help dialog (X or backdrop) returns focus to its trigger.
      if((state.name==='settings-help-close-button'||state.name==='settings-help-backdrop')&&!failure){
        const closed=await page.evaluate(()=>{const dialog=document.querySelector('#dialog'),active=document.activeElement;return {open:Boolean(dialog?.open),focused:String(active?.textContent||'').trim().slice(0,24),isTrigger:Boolean(active&&/打开使用帮助/.test(active.textContent||''))};});
        if(closed.open){stateReport.debug=await page.evaluate(()=>globalThis.__backdrop);stateReport.issues.push({type:'dialog-close',severity:'hard',detail:state.name+' did not close the dialog'});}
        if(!closed.isTrigger)stateReport.issues.push({type:'dialog-close',severity:'hard',detail:'focus returned to "'+closed.focused+'" instead of the trigger'});
      }
      // The about section must finish loading its version.
      if(state.name==='settings-bottom'&&!failure){
        const about=await page.evaluate(()=>{const versions=[...document.querySelectorAll('.settings-version')].map(element=>(element.textContent||'').trim());return {version:versions.join(' '),stuck:versions.some(text=>/正在读取/.test(text))};});
        if(about.stuck||!about.version||!/版本|未知/.test(about.version))stateReport.issues.push({type:'settings-about',severity:'hard',detail:'version line reads "'+about.version+'"'});
      }
      // Source rows separate the last check from the last successful read.
      if(state.name==='settings'&&!failure){
        const meta=await page.evaluate(()=>[...document.querySelectorAll('.source-meta')].map(element=>(element.textContent||'').replace(/\s+/g,' ').trim()));
        if(!meta.some(text=>text.includes('最近成功')))stateReport.issues.push({type:'source-meta',severity:'hard',detail:'no source row shows a last-success time'});
        if(!meta.some(text=>text.includes('最近检查')&&text.includes('读取方式')))stateReport.issues.push({type:'source-meta',severity:'hard',detail:'source meta line is incomplete'});
      }
      // A submitted check reports when the refreshed status actually lands.
      if(state.name==='settings-check-complete'&&!failure){
        const done=await page.evaluate(()=>{const feedback=document.querySelector('.settings-feedback');const control=[...document.querySelectorAll('.settings-actions .button')].find(element=>/立即检查所有来源/.test(element.textContent||''));return {message:(feedback?.textContent||'').trim(),disabled:Boolean(control?.disabled),focused:document.activeElement===control};});
        if(!/已更新/.test(done.message))stateReport.issues.push({type:'check-refresh',severity:'hard',detail:'feedback did not confirm the refresh: "'+done.message+'"'});
        if(done.disabled)stateReport.issues.push({type:'check-refresh',severity:'hard',detail:'check button stayed disabled'});
        if(!done.focused)stateReport.issues.push({type:'check-refresh',severity:'hard',detail:'focus left the check button after refresh'});
      }
      // A long source id truncates with an ellipsis and keeps the full id in title.
      if(state.name==='settings-long-source'&&!failure){
        const source=await page.evaluate(()=>{
          const ids=[...document.querySelectorAll('.source-id')];
          const long=ids.find(element=>(element.textContent||'').length>40);
          if(!long)return null;
          const style=getComputedStyle(long);
          return {length:(long.textContent||'').length,ellipsis:style.textOverflow,nowrap:style.whiteSpace,overflow:style.overflow,title:long.getAttribute('title'),scroll:long.scrollWidth>long.clientWidth,pageOverflow:document.documentElement.scrollWidth>innerWidth+1};
        });
        if(!source)stateReport.issues.push({type:'long-source',severity:'hard',detail:'long source id row not found'});
        else{
          if(source.ellipsis!=='ellipsis'||source.nowrap!=='nowrap'||source.overflow!=='hidden')stateReport.issues.push({type:'long-source',severity:'hard',detail:'source id is not truncating ('+source.ellipsis+'/'+source.nowrap+'/'+source.overflow+')'});
          if(width<=390&&!source.scroll)stateReport.issues.push({type:'long-source',severity:'hard',detail:'source id fits without truncating on a narrow screen'});
          if(!source.title||source.length<=40)stateReport.issues.push({type:'long-source',severity:'hard',detail:'source id title/length missing'});
          if(source.pageOverflow)stateReport.issues.push({type:'long-source',severity:'hard',detail:'long source id overflowed the page'});
        }
      }
      // Long project paths stay at two lines on narrow screens.
      if(state.name==='integration-long-path-clamp'&&!failure){
        const path=await page.evaluate(()=>globalThis.__pathClamp);
        if(!path)stateReport.issues.push({type:'long-path',severity:'hard',detail:'detail path did not render'});
        else{
          if(width<=700&&path.clamp!=='2')stateReport.issues.push({type:'long-path',severity:'hard',detail:'narrow path is not clamped (line-clamp '+path.clamp+')'});
          if(width>700&&path.clamp==='2')stateReport.issues.push({type:'long-path',severity:'hard',detail:'desktop path should stay fully readable'});
          if(!path.title)stateReport.issues.push({type:'long-path',severity:'hard',detail:'full path is not available in title'});
          if(path.overflow)stateReport.issues.push({type:'long-path',severity:'hard',detail:'long path overflowed the page'});
        }
      }
      // Adding a project explains a bad path, accepts duplicates and submits with Enter.
      if(state.name==='integration-add-project-focus'&&!failure){
        const add=await page.evaluate(()=>globalThis.__addFocus);
        if(!add?.opened?.open)stateReport.issues.push({type:'add-project',severity:'hard',detail:'Enter did not open the add-project form'});
        else if(add.opened.focused!=='project-root')stateReport.issues.push({type:'add-project',severity:'hard',detail:'focus did not move to the directory field'});
        if(add?.closed?.open)stateReport.issues.push({type:'add-project',severity:'hard',detail:'Escape did not close the form'});
        if(!add?.closed?.focused)stateReport.issues.push({type:'add-project',severity:'hard',detail:'Escape did not return focus to the fold head'});
        if(!add?.cancelled)stateReport.issues.push({type:'add-project',severity:'hard',detail:'cancel action is missing'});
        else{
          if(add.cancelled.open)stateReport.issues.push({type:'add-project',severity:'hard',detail:'cancel did not close the form'});
          if(!add.cancelled.focused)stateReport.issues.push({type:'add-project',severity:'hard',detail:'cancel did not return focus to the fold head'});
        }
      }
      if(state.name==='integration-add-project-nonexistent'&&!failure){
        const add=await page.evaluate(()=>({error:(document.querySelector('.sharing-add-form .form-error')?.textContent||'').trim(),open:Boolean(document.querySelector('.sharing-add')?.open),value:(document.querySelector('.sharing-add-form input')?.value||'')}));
        if(!add.error)stateReport.issues.push({type:'add-project',severity:'hard',detail:'invalid path showed no error'});
        else if(!/目录.*不存在|不存在.*目录/.test(add.error)||/ENOENT/.test(add.error))stateReport.issues.push({type:'add-project',severity:'hard',detail:'invalid path message is "'+add.error+'"'});
        if(!add.open)stateReport.issues.push({type:'add-project',severity:'hard',detail:'form closed after an invalid path'});
        if(!add.value)stateReport.issues.push({type:'add-project',severity:'hard',detail:'invalid path was cleared from the input'});
      }
      if(state.name==='integration-add-project-duplicate'&&!failure){
        const add=await page.evaluate(()=>({error:Boolean(document.querySelector('.sharing-add-form .form-error')),open:Boolean(document.querySelector('.sharing-add')?.open),selected:(document.querySelector('.sharing-project[aria-pressed="true"] .sharing-project-name')?.textContent||'').trim(),rows:document.querySelectorAll('.sharing-list .sharing-project').length}));
        if(add.error)stateReport.issues.push({type:'add-project',severity:'hard',detail:'duplicate path showed an error'});
        if(add.open)stateReport.issues.push({type:'add-project',severity:'hard',detail:'form stayed open for a duplicate path'});
        if(add.selected!=='示例项目')stateReport.issues.push({type:'add-project',severity:'hard',detail:'duplicate path selected "'+add.selected+'"'});
      }
      if(state.name==='integration-add-project-enter'&&!failure){
        const add=await page.evaluate(()=>({error:Boolean(document.querySelector('.sharing-add-form .form-error')),busy:Boolean(document.querySelector('.sharing-add-form [aria-busy="true"]'))}));
        if(!add.error&&!add.busy)stateReport.issues.push({type:'add-project',severity:'hard',detail:'Enter did not submit the add-project form'});
      }
      // Reloading from the reader options reports its outcome.
      if(state.name==='library-reload-session'&&!failure){
        const reload=await page.evaluate(()=>({feedback:(document.querySelector('.conversation-option-list .dialog-feedback, .conversation-info .option-feedback')?.textContent||'').trim(),rows:document.querySelectorAll('#history .message').length,error:Boolean(document.querySelector('#detail .read-error'))}));
        if(!reload.rows)stateReport.issues.push({type:'reload',severity:'hard',detail:'history disappeared after a reload'});
        if(reload.error)stateReport.issues.push({type:'reload',severity:'hard',detail:'reload produced an error panel'});
      }
      if(state.name==='library-handoff-fallback'&&!failure){
        stateReport.debug=await page.evaluate(()=>[...document.querySelectorAll('[tabindex]:not([tabindex="-1"])')].map(element=>({tag:element.tagName.toLowerCase(),id:element.id,className:String(element.className||''),tabindex:element.getAttribute('tabindex'),rect:(()=>{const r=element.getBoundingClientRect();return [Math.round(r.width),Math.round(r.height)];})()})).filter(entry=>entry.rect[1]<44||entry.rect[0]<44));
      }
      // When clipboard is denied the handoff falls back to a selectable textarea.
      if(state.name==='library-handoff-fallback'&&!failure){
        const fallback=await page.evaluate(()=>globalThis.__handoffFallback);const denied=fallback?.denied,recovered=fallback?.recovered;
        if(!denied?.textarea)stateReport.issues.push({type:'handoff',severity:'hard',detail:'clipboard denial did not reveal the manual-copy textarea'});
        else if(!denied.textarea.focused||!denied.textarea.selected||denied.textarea.length<10)stateReport.issues.push({type:'handoff',severity:'hard',detail:'manual-copy textarea is not focused/selected'});
        if(denied?.state!=='error'||!/未允许|手动复制/.test(denied?.message||''))stateReport.issues.push({type:'handoff',severity:'hard',detail:'clipboard denial message is "'+denied?.message+'"'});
        if(recovered?.state!=='success'||!/已复制/.test(recovered.message||''))stateReport.issues.push({type:'handoff',severity:'hard',detail:'clipboard retry did not recover: '+JSON.stringify(recovered)});
        else if(recovered.button!=='复制前情')stateReport.issues.push({type:'handoff',severity:'hard',detail:'handoff button after retry is "'+recovered.button+'"'});
      }
      // The search shortcut must not hijack an open dialog.
      if(state.name==='shortcut-k-dialog'&&!failure){
        const shortcut=await page.evaluate(()=>{const dialog=document.querySelector('#dialog');return {open:Boolean(dialog?.open),inside:Boolean(dialog?.contains(document.activeElement)),searchFocused:document.activeElement===document.querySelector('#session-search')};});
        if(!shortcut.open)stateReport.issues.push({type:'shortcut',severity:'hard',detail:'Control+K closed the dialog'});
        else if(!shortcut.inside)stateReport.issues.push({type:'shortcut',severity:'hard',detail:'focus left the dialog after Control+K'});
        if(shortcut.searchFocused)stateReport.issues.push({type:'shortcut',severity:'hard',detail:'Control+K moved focus to the hidden catalog search'});
      }
      // Loading every page removes the pager and keeps the full list.
      if(state.name==='library-pagination-exhausted'&&!failure){
        const exhausted=await page.evaluate(()=>({more:Boolean([...document.querySelectorAll('button')].find(button=>/加载更多会话/.test(button.textContent||''))),rows:document.querySelectorAll('.session-item').length}));
        if(exhausted.more)stateReport.issues.push({type:'pagination',severity:'hard',detail:'pager stayed after the last page'});
        if(exhausted.rows<45)stateReport.issues.push({type:'pagination',severity:'hard',detail:'only '+exhausted.rows+' rows loaded'});
      }
      // The jobs table scroll region is labelled, focusable and shows a ring.
      if(state.name==='settings-jobs'&&!failure){
        const table=await page.evaluate(()=>{
          const region=document.querySelector('.table-scroll');
          if(!region)return null;
          const style=getComputedStyle(region);
          return {role:region.getAttribute('role'),label:(region.getAttribute('aria-label')||'').trim(),tabindex:region.getAttribute('tabindex'),outline:style.outlineStyle,keyboardFocused:document.activeElement===region,overflow:region.scrollWidth>region.clientWidth+2};
        });
        if(!table)stateReport.issues.push({type:'jobs-table',severity:'hard',detail:'jobs table region is missing'});
        else{
          if(table.role!=='region'||!table.label)stateReport.issues.push({type:'jobs-table',severity:'hard',detail:'jobs table lacks region/aria-label'});
          if(table.tabindex!=='0')stateReport.issues.push({type:'jobs-table',severity:'hard',detail:'jobs table is not keyboard scrollable'});
          if(!table.keyboardFocused)stateReport.issues.push({type:'jobs-table',severity:'hard',detail:'Tab did not reach the jobs table region'});
          else if(table.outline==='none')stateReport.issues.push({type:'jobs-table',severity:'hard',detail:'keyboard-focused jobs table shows no ring'});
          if(width<=430&&!table.overflow)stateReport.issues.push({type:'jobs-table',severity:'hard',detail:'narrow jobs table should scroll horizontally'});
        }
      }
      // The jobs fold stays open while a new job arrives from the check action.
      if(state.name==='settings-jobs-open-refresh'&&!failure){
        const refresh=await page.evaluate(()=>globalThis.__jobsRefresh);
        if(!refresh||!refresh.open)stateReport.issues.push({type:'jobs-refresh',severity:'hard',detail:'jobs fold closed after refresh'});
        else if(refresh.after<=refresh.before&&refresh.firstAfter===refresh.firstBefore)stateReport.issues.push({type:'jobs-refresh',severity:'hard',detail:'no new job appeared ('+refresh.before+' -> '+refresh.after+')'});
      }
      // Disclosure folds must open from the keyboard.
      if(state.name==='settings-folds-keyboard'&&!failure){
        const folds=await page.evaluate(()=>globalThis.__folds);
        if(!folds?.error)stateReport.issues.push({type:'folds',severity:'hard',detail:'source error fold did not open with Enter'});
        if(!folds?.jobs)stateReport.issues.push({type:'folds',severity:'hard',detail:'jobs fold did not open with Enter'});
        if(!folds?.errorFocused||!folds?.jobsFocused)stateReport.issues.push({type:'folds',severity:'hard',detail:'focus left the disclosure summary after toggling'});
      }
      // Forced colors must keep a boundary on every visible control.
      if(state.name.startsWith('media-forced-')&&!failure){
        const missing=await page.evaluate(()=>{
          const visible=element=>{const rect=element.getBoundingClientRect();return rect.width>1&&rect.height>1&&getComputedStyle(element).visibility!=='hidden'&&!element.closest('dialog:not([open])');};
          const noBoundary=[];
          for(const element of document.querySelectorAll('button,input:not([type=hidden]),select,textarea,[role="button"],summary')){
            if(!visible(element)||['checkbox','radio','range','color'].includes(element.type))continue;
            const style=getComputedStyle(element);
            const border=['Top','Right','Bottom','Left'].some(side=>parseFloat(style['border'+side+'Width'])>0);
            const outline=style.outlineStyle!=='none'&&parseFloat(style.outlineWidth)>0;
            if(!border&&!outline)noBoundary.push(element.tagName.toLowerCase()+'.'+String(element.className||'').slice(0,32));
          }
          return noBoundary;
        });
        if(missing.length)stateReport.issues.push({type:'forced-colors',severity:'hard',detail:missing.slice(0,8).join(', ')+' have no boundary'});
      }
      // Reduced motion removes every transition and animation.
      if(state.name==='media-reduced'&&!failure){
        const moving=await page.evaluate(()=>{
          const bad=[];
          for(const selector of ['.sharing-primary','.sharing-project','.sharing-copy','.session-open','.nav-item','.button','dialog','.toast']){
            const element=document.querySelector(selector);if(!element)continue;
            const style=getComputedStyle(element);
            if(style.transitionDuration!=='0s'||style.animationDuration!=='0s')bad.push(selector+':'+style.transitionDuration+'/'+style.animationDuration);
          }
          return bad;
        });
        if(moving.length)stateReport.issues.push({type:'reduced-motion',severity:'hard',detail:moving.slice(0,6).join(', ')});
      }
      // Keyboard tab order starts at the skip link and every stop shows a focus ring.
      if(state.name.startsWith('focus-')&&!failure){
        const trail=await page.evaluate(()=>globalThis.__focusTrail||[]);stateReport.debug=trail;
        if(browserName!=='webkit'&&trail.length<6)stateReport.issues.push({type:'focus',severity:'hard',detail:'tab reached only '+trail.length+' controls'});
        if(browserName!=='webkit'&&trail.length&&!String(trail[0].class).includes('skip-link'))stateReport.issues.push({type:'focus',severity:'hard',detail:'first tab stop is '+trail[0].tag+'.'+trail[0].class});
        {
          const missing=trail.filter(item=>!item.outline).map(item=>item.tag+'.'+item.class);
          if(missing.length)stateReport.issues.push({type:'focus',severity:'hard',detail:'no visible focus ring on: '+missing.slice(0,6).join(', ')});
          const key=item=>item.tag+'|'+item.class+'|'+item.text,stuck=[];
          for(let index=1;index<trail.length;index++)if(key(trail[index])===key(trail[index-1]))stuck.push(key(trail[index]));
          if(stuck.length)stateReport.issues.push({type:'focus',severity:'hard',detail:'Tab did not advance from: '+stuck.slice(0,3).join(', ')});
        }
      }
      // Extreme titles and paths must clamp instead of breaking the layout.
      if(state.name==='library-long-title'&&!failure){
        const long=await page.evaluate(()=>{
          const title=document.querySelector('.detail-title'),rowTitle=document.querySelector('.session-item.selected .item-title');
          const titleStyle=title?getComputedStyle(title):null,rowStyle=rowTitle?getComputedStyle(rowTitle):null;
          return {readerLines:title?Math.round(title.getBoundingClientRect().height/parseFloat(titleStyle.lineHeight||'20')):0,clamped:titleStyle?titleStyle.webkitLineClamp:null,rowOverflow:rowStyle?rowStyle.textOverflow:null,rowWhiteSpace:rowStyle?rowStyle.whiteSpace:null,scroll:document.documentElement.scrollWidth>innerWidth+1};
        });
        if(!long.clamped||long.clamped==='none')stateReport.issues.push({type:'long-title',severity:'hard',detail:'reader title is not line-clamped'});
        const tabTitle=await page.evaluate(()=>({title:document.title,length:Array.from(document.title).length}));
        if(tabTitle.length>90)stateReport.issues.push({type:'long-title',severity:'hard',detail:'window title is '+tabTitle.length+' characters'});
        if(!/Sessora$/.test(tabTitle.title))stateReport.issues.push({type:'long-title',severity:'hard',detail:'window title does not end with the product name'});
        if(long.rowOverflow!=='ellipsis'||long.rowWhiteSpace!=='nowrap')stateReport.issues.push({type:'long-title',severity:'hard',detail:'catalog title does not ellipsize ('+long.rowOverflow+'/'+long.rowWhiteSpace+')'});
        if(long.scroll)stateReport.issues.push({type:'long-title',severity:'hard',detail:'long title introduced horizontal overflow'});
      }
      if(state.name==='integration-long-project'&&!failure){
        const long=await page.evaluate(()=>{
          const name=document.querySelector('.sharing-project-name'),detail=document.querySelector('.sharing-detail-name'),path=document.querySelector('.sharing-detail-path');
          const nameStyle=name?getComputedStyle(name):null,pathStyle=path?getComputedStyle(path):null;
          return {detailText:(detail?.textContent||'').trim().slice(0,20),nameOverflow:nameStyle?nameStyle.textOverflow:null,pathWrap:pathStyle?pathStyle.overflowWrap:null,scroll:document.documentElement.scrollWidth>innerWidth+1};
        });
        if(!long.detailText.includes('并且这里还有第二层'))stateReport.issues.push({type:'long-project',severity:'hard',detail:'long project was not selected'});
        if(long.nameOverflow!=='ellipsis')stateReport.issues.push({type:'long-project',severity:'hard',detail:'sidebar project name does not ellipsize'});
        if(!['anywhere','break-word'].includes(long.pathWrap))stateReport.issues.push({type:'long-project',severity:'hard',detail:'detail path does not wrap ('+long.pathWrap+')'});
        if(long.scroll)stateReport.issues.push({type:'long-project',severity:'hard',detail:'long project introduced horizontal overflow'});
      }
      // Escape and the back button both leave the narrow reader with focus kept.
      if(state.name==='library-reader-escape'&&!failure&&width<=700){
        const escaped=await page.evaluate(()=>globalThis.__escaped);
        if(!escaped||escaped.detailOpen)stateReport.issues.push({type:'reader-escape',severity:'hard',detail:'Escape did not leave the reader'});
        else if(!escaped.catalogVisible)stateReport.issues.push({type:'reader-escape',severity:'hard',detail:'the catalog stayed hidden'});
        else if(!escaped.focused)stateReport.issues.push({type:'reader-escape',severity:'hard',detail:'focus did not return to the selected row'});
      }
      if(state.name==='library-mobile-back-scroll'&&!failure&&width<=700){
        const back=await page.evaluate(()=>globalThis.__backScroll);
        if(!back)stateReport.issues.push({type:'mobile-back',severity:'hard',detail:'back-scroll state did not run'});
        else{
          if(back.detailOpen)stateReport.issues.push({type:'mobile-back',severity:'hard',detail:'reader stayed open'});
          if(!back.focused)stateReport.issues.push({type:'mobile-back',severity:'hard',detail:'focus did not return to the selected row'});
          if(back.scrollTop<200)stateReport.issues.push({type:'mobile-back',severity:'hard',detail:'catalog scroll position was lost ('+back.scrollTop+')'});
          if(!back.visible)stateReport.issues.push({type:'mobile-back',severity:'hard',detail:'selected row is not visible after returning'});
        }
      }
      // Narrow back keeps the selected row focused and returns to the catalog.
      if(state.name==='library-mobile-back'&&!failure&&width<=700){
        const back=await page.evaluate(()=>{const workspace=document.querySelector('#workspace');const selected=document.querySelector('.session-item.selected .session-open');return {detailOpen:Boolean(workspace?.classList.contains('detail-open')),focusOnSelected:document.activeElement===selected,focusedClass:String(document.activeElement?.className||'').slice(0,40),catalogVisible:getComputedStyle(document.querySelector('#catalog')||document.body).display!=='none'};});
        if(back.detailOpen)stateReport.issues.push({type:'mobile-back',severity:'hard',detail:'back left the reader open'});
        if(!back.catalogVisible)stateReport.issues.push({type:'mobile-back',severity:'hard',detail:'back did not reveal the catalog'});
        if(!back.focusOnSelected)stateReport.issues.push({type:'mobile-back',severity:'hard',detail:'focus went to "'+back.focusedClass+'" instead of the selected session'});
      }
      // A deep link must select the addressed session and show it in the reader.
      if(state.name==='library-deeplink'&&!failure){
        const deep=await page.evaluate(()=>({selected:(document.querySelector('.session-item.selected .item-title')?.textContent||'').trim(),reader:(document.querySelector('.detail-title')?.textContent||'').trim(),h1:(document.querySelector('h1')?.textContent||'').trim()}));
        if(!deep.selected)stateReport.issues.push({type:'deeplink',severity:'hard',detail:'deep link selected no catalog row'});
        if(!deep.reader.includes('临时目录会话'))stateReport.issues.push({type:'deeplink',severity:'hard',detail:'reader title "'+deep.reader+'" does not match the linked session'});
        if(deep.h1!=='对话与续聊')stateReport.issues.push({type:'deeplink',severity:'hard',detail:'page heading "'+deep.h1+'" changed for a deep link'});
      }
      // A deep link can carry both a session and a search query.
      if(state.name==='library-deeplink-with-search'&&!failure){
        const deep=await page.evaluate(()=>({
          reader:(document.querySelector('.detail-title')?.textContent||'').trim(),
          hits:document.querySelectorAll('.search-result').length,
          params:[...new URLSearchParams(location.search).keys()],
          error:Boolean(document.querySelector('.catalog-error'))||Boolean(document.querySelector('#detail .read-error'))
        }));
        if(!deep.reader.includes('临时目录会话'))stateReport.issues.push({type:'deeplink',severity:'hard',detail:'reader shows "'+deep.reader+'"'});
        if(!deep.hits)stateReport.issues.push({type:'deeplink',severity:'hard',detail:'search hits were lost with a session deep link'});
        if(!deep.params.includes('uid')||!deep.params.includes('q'))stateReport.issues.push({type:'deeplink',severity:'hard',detail:'URL lost uid/q: '+JSON.stringify(deep.params)});
        if(deep.error)stateReport.issues.push({type:'deeplink',severity:'hard',detail:'q+uid deep link produced an error'});
      }
      // Project, source and search combine and survive clearing only the query.
      if(state.name==='library-filters-persist'&&!failure){
        const filters=await page.evaluate(()=>globalThis.__filters);
        if(!filters?.before?.project||filters.before.source!=='Codex'||filters.before.query!=='登录流程')stateReport.issues.push({type:'filters',severity:'hard',detail:'combined filters did not all apply: '+JSON.stringify(filters?.before)});
        if(!filters?.before?.hits&&!filters?.before?.rows)stateReport.issues.push({type:'filters',severity:'hard',detail:'combined filters produced no results'});
        if(!filters?.after?.project||filters.after.source!=='Codex')stateReport.issues.push({type:'filters',severity:'hard',detail:'clearing the query dropped project/source: '+JSON.stringify(filters?.after)});
        if(filters?.after?.query!=='')stateReport.issues.push({type:'filters',severity:'hard',detail:'query was not cleared'});
        if(!filters?.after?.rows)stateReport.issues.push({type:'filters',severity:'hard',detail:'catalog stayed empty after clearing the query'});
        if(/[?&]q=/.test(filters?.after?.url||''))stateReport.issues.push({type:'filters',severity:'hard',detail:'URL still carries q'});
      }
      // The source popover must open, focus its search and offer every source.
      if(state.name==='library-source-picker'&&!failure){
        const picker=await page.evaluate(()=>{const menu=document.querySelector('#source-menu'),trigger=document.querySelector('.source-picker-trigger');return {open:Boolean(menu?.matches(':popover-open')),expanded:trigger?.getAttribute('aria-expanded'),focusInside:Boolean(menu?.contains(document.activeElement)),options:menu?.querySelectorAll('.source-picker-option').length||0};});
        if(!picker.open)stateReport.issues.push({type:'source-picker',severity:'hard',detail:'source popover did not open'});
        if(picker.expanded!=='true')stateReport.issues.push({type:'source-picker',severity:'hard',detail:'trigger aria-expanded is '+picker.expanded});
        if(!picker.focusInside)stateReport.issues.push({type:'source-picker',severity:'hard',detail:'focus did not move into the source popover'});
        if(picker.options<5)stateReport.issues.push({type:'source-picker',severity:'hard',detail:'expected 5 source options, found '+picker.options});
      }
      if(state.name==='library-source-picker-empty'&&!failure){
        const empty=await page.evaluate(()=>{const node=document.querySelector('.source-picker-empty');return {visible:Boolean(node&&!node.hidden&&node.getBoundingClientRect().height>0),text:(node?.textContent||'').trim(),options:document.querySelectorAll('.source-picker-option').length};});
        if(!empty.visible||!empty.text)stateReport.issues.push({type:'source-picker',severity:'hard',detail:'empty filter state is not explained'});
        if(empty.options)stateReport.issues.push({type:'source-picker',severity:'hard',detail:'filtering to nothing still lists '+empty.options+' options'});
      }
      if(state.name==='library-source-picker-select'&&!failure){
        const selected=await page.evaluate(()=>({label:(document.querySelector('.source-picker-label')?.textContent||'').trim(),source:new URLSearchParams(location.search).get('source'),rows:document.querySelectorAll('.session-item').length}));
        if(selected.label!=='Codex')stateReport.issues.push({type:'source-picker',severity:'hard',detail:'trigger label stayed "'+selected.label+'"'});
        if(selected.source!=='codex')stateReport.issues.push({type:'source-picker',severity:'hard',detail:'URL source is '+selected.source});
        if(!selected.rows)stateReport.issues.push({type:'source-picker',severity:'hard',detail:'choosing a source left no sessions'});
      }
      // Keyboard load-more keeps focus inside the catalog after the list rebuilds.
      if(state.name==='library-pagination-keyboard'&&!failure){
        const focused=await page.evaluate(()=>{const element=document.activeElement;return {tag:element?.tagName.toLowerCase()||'',class:String(element?.className||'').slice(0,40),inCatalog:Boolean(element?.closest?.('#catalog')),rows:document.querySelectorAll('.session-item').length};});
        if(focused.rows<=30)stateReport.issues.push({type:'focus',severity:'hard',detail:'keyboard load more appended nothing ('+focused.rows+' rows)'});
        if(!focused.inCatalog)stateReport.issues.push({type:'focus',severity:'hard',detail:'focus left the catalog after load more: '+focused.tag+'.'+focused.class});
      }
      // Load more must append a second page instead of replacing or repeating it.
      if(state.name==='library-pagination'&&!failure){
        const value=await page.evaluate(()=>globalThis.__pagination);
        if(!value)stateReport.issues.push({type:'pagination',severity:'hard',detail:'pagination state did not run'});
        else if(value.after<=value.before)stateReport.issues.push({type:'pagination',severity:'hard',detail:'load more appended nothing ('+value.before+' -> '+value.after+')'});
      }
      // Copying a catalog link must confirm in the toast and put a uid link on the clipboard.
      if(state.name==='library-copy-toast'&&!failure){
        const copied=await page.evaluate(async()=>{const toastNode=document.querySelector('#toast');let clipboard='';try{clipboard=await navigator.clipboard.readText();}catch{}return {message:(toastNode?.textContent||'').trim(),hidden:Boolean(toastNode?.hidden),clipboard};});
        if(copied.hidden||!copied.message)stateReport.issues.push({type:'copy',severity:'hard',detail:'copy action showed no toast'});
        if(browserName==='chromium'&&!/uid=/.test(copied.clipboard))stateReport.issues.push({type:'copy',severity:'hard',detail:'clipboard does not hold a uid link: '+(copied.clipboard||'(empty)').slice(0,80)});
      }
      // Adding a project without a directory must explain the error and mark the field.
      if(state.name==='integration-add-project-invalid'&&!failure){
        const form=await page.evaluate(()=>{const error=document.querySelector('.sharing-add-form .form-error');const input=document.querySelector('.sharing-add-form input[name="project-root"]');return {message:(error?.textContent||'').trim(),invalid:input?.getAttribute('aria-invalid'),focused:document.activeElement===input};});
        if(!form.message)stateReport.issues.push({type:'add-project',severity:'hard',detail:'empty submit produced no message'});
        if(form.invalid!=='true')stateReport.issues.push({type:'add-project',severity:'hard',detail:'empty field is not aria-invalid'});
        if(!form.focused)stateReport.issues.push({type:'add-project',severity:'hard',detail:'error did not focus the directory field'});
      }
      // A valid directory adds, selects and shows the new project.
      if(state.name==='integration-add-project-success'&&!failure){
        const added=await page.evaluate(()=>({rows:document.querySelectorAll('.sharing-list .sharing-project').length,selected:(document.querySelector('.sharing-project[aria-pressed="true"] .sharing-project-name')?.textContent||'').trim(),detail:(document.querySelector('.sharing-detail-name')?.textContent||'').trim(),formError:Boolean(document.querySelector('.sharing-add-form .form-error')),foldOpen:Boolean(document.querySelector('.sharing-add')?.open)}));
        const expected=thirds.find(([candidate])=>candidate===width)[1].split('/').at(-1);
        if(added.rows!==4)stateReport.issues.push({type:'add-project',severity:'hard',detail:'expected 4 project rows, found '+added.rows});
        if(added.selected!==expected)stateReport.issues.push({type:'add-project',severity:'hard',detail:'new project is not selected: "'+added.selected+'"'});
        if(added.detail!==expected)stateReport.issues.push({type:'add-project',severity:'hard',detail:'detail pane still shows "'+added.detail+'"'});
        if(added.formError||added.foldOpen)stateReport.issues.push({type:'add-project',severity:'hard',detail:'add form did not reset after success'});
      }
      // Project search filters the sidebar and explains an empty result.
      if(state.name==='integration-project-filter'&&!failure){
        const filtered=await page.evaluate(()=>({rows:document.querySelectorAll('.sharing-list .sharing-project').length,name:(document.querySelector('.sharing-project-name')?.textContent||'').trim()}));
        if(filtered.rows!==1)stateReport.issues.push({type:'project-filter',severity:'hard',detail:'filter left '+filtered.rows+' rows'});
        if(filtered.name!=='第二个项目')stateReport.issues.push({type:'project-filter',severity:'hard',detail:'unexpected filtered row "'+filtered.name+'"'});
      }
      if(state.name==='integration-project-filter-empty'&&!failure){
        const empty=await page.evaluate(()=>{const note=document.querySelector('.sharing-no-match');return {rows:document.querySelectorAll('.sharing-list .sharing-project').length,visible:Boolean(note&&!note.hidden),message:(note?.textContent||'').trim()};});
        if(empty.rows)stateReport.issues.push({type:'project-filter',severity:'hard',detail:'empty filter still shows '+empty.rows+' rows'});
        if(!empty.visible||!empty.message)stateReport.issues.push({type:'project-filter',severity:'hard',detail:'empty filter result is not explained'});
      }
      // Arrow keys walk the project list in order; Escape clears the project filter.
      if(state.name==='integration-keyboard'&&!failure){
        const keys=await page.evaluate(()=>globalThis.__keys);
        if(!keys||!keys.before||!keys.after)stateReport.issues.push({type:'project-keys',severity:'hard',detail:'arrow keys did not move project focus ('+JSON.stringify(keys)+')'});
        else if(keys.after===keys.before)stateReport.issues.push({type:'project-keys',severity:'hard',detail:'ArrowDown kept focus on "'+keys.before+'"'});
        else if(keys.back!==keys.before)stateReport.issues.push({type:'project-keys',severity:'hard',detail:'ArrowUp did not return to "'+keys.before+'"'});
      }
      if(state.name==='integration-search-escape'&&!failure){
        const escaped=await page.evaluate(()=>({value:document.querySelector('#project-search')?.value,rows:document.querySelectorAll('.sharing-list .sharing-project').length,noMatch:Boolean(document.querySelector('.sharing-no-match')&&!document.querySelector('.sharing-no-match').hidden)}));
        if(escaped.value!=='')stateReport.issues.push({type:'project-filter',severity:'hard',detail:'Escape left "'+escaped.value+'" in the filter'});
        if(escaped.rows<2||escaped.noMatch)stateReport.issues.push({type:'project-filter',severity:'hard',detail:'Escape did not restore the project list'});
      }
      // First run: one clear setup call to action, then a usable project page.
      if(state.name==='first-run-integration'&&!failure){
        const first=await page.evaluate(()=>({heading:(document.querySelector('.sharing-empty h2')?.textContent||'').trim(),form:Boolean(document.querySelector('.sharing-empty .sharing-add-form input')),rows:document.querySelectorAll('.sharing-project').length,h1:(document.querySelector('h1')?.textContent||'').trim()}));
        if(first.heading!=='先选择一个项目目录')stateReport.issues.push({type:'first-run',severity:'hard',detail:'empty heading is "'+first.heading+'"'});
        if(!first.form)stateReport.issues.push({type:'first-run',severity:'hard',detail:'first-run page has no add-project form'});
        if(first.rows)stateReport.issues.push({type:'first-run',severity:'hard',detail:'empty page already lists '+first.rows+' projects'});
        if(first.h1!=='连接 AI 工具')stateReport.issues.push({type:'first-run',severity:'hard',detail:'page heading is "'+first.h1+'"'});
      }
      if(state.name==='first-run-add-project'&&!failure){
        const added=await page.evaluate(()=>({page:Boolean(document.querySelector('.sharing-page:not(.sharing-page-single)')),name:(document.querySelector('.sharing-detail-name')?.textContent||'').trim(),rows:document.querySelectorAll('.sharing-project').length,receipt:(document.querySelector('.sharing-receipt')?.textContent||'').trim(),primary:(document.querySelector('.sharing-primary')?.textContent||'').trim(),clients:document.querySelectorAll('#sharing-clients-list > .sharing-client').length}));
        if(!added.page)stateReport.issues.push({type:'first-run',severity:'hard',detail:'adding the first project did not leave the empty layout'});
        const expectedName=firstRuns.find(([candidate])=>candidate===width)[1].split('/').at(-1);
        if(added.name!==expectedName)stateReport.issues.push({type:'first-run',severity:'hard',detail:'detail shows "'+added.name+'", expected "'+expectedName+'"'});
        if(added.rows!==1)stateReport.issues.push({type:'first-run',severity:'hard',detail:'expected 1 project row, found '+added.rows});
        if(!/尚未检测到正在使用的项目工具/.test(added.receipt))stateReport.issues.push({type:'first-run',severity:'hard',detail:'receipt is "'+added.receipt+'"'});
        if(added.primary!=='一键连上常用工具'||added.clients<1)stateReport.issues.push({type:'first-run',severity:'hard',detail:'unexpected primary/clients: '+added.primary+'/'+added.clients});
      }
      if(state.name==='first-run-library'&&!failure){
        const empty=await page.evaluate(()=>({catalog:(document.querySelector('#catalog .catalog-empty')?.textContent||'').includes('还没有收录到会话'),title:(document.querySelector('#detail .empty h2')?.textContent||'').trim(),action:[...document.querySelectorAll('#detail .empty .button')].some(button=>/去连接 AI 工具/.test(button.textContent||''))}));
        if(!empty.catalog)stateReport.issues.push({type:'first-run',severity:'hard',detail:'catalog does not explain the empty library'});
        if(empty.title!=='还没有收录到会话')stateReport.issues.push({type:'first-run',severity:'hard',detail:'reader empty title is "'+empty.title+'"'});
        if(!empty.action)stateReport.issues.push({type:'first-run',severity:'hard',detail:'reader empty state has no next action'});
      }
      if(state.name==='first-run-settings'&&!failure){
        const settings=await page.evaluate(()=>({sources:(document.querySelector('.source-empty')?.textContent||'').trim(),rows:document.querySelectorAll('.source-row').length,version:(document.querySelector('.settings-version')?.textContent||'').trim()}));
        if(!/还没有历史来源/.test(settings.sources))stateReport.issues.push({type:'first-run',severity:'hard',detail:'sources empty state reads "'+settings.sources+'"'});
        if(settings.rows)stateReport.issues.push({type:'first-run',severity:'hard',detail:'empty sources list shows '+settings.rows+' rows'});
        if(!/版本|未知/.test(settings.version))stateReport.issues.push({type:'first-run',severity:'hard',detail:'version line reads "'+settings.version+'"'});
      }
      // A single client failure keeps the successful writes and offers a focused retry.
      if(state.name==='integration-partial-failure'&&!failure){
        const partial=await page.evaluate(()=>{
          const rows=[...document.querySelectorAll('#sharing-clients-list > .sharing-client')].map(row=>({kind:row.dataset.client,state:row.dataset.state,word:(row.querySelector('.sharing-client-word')?.textContent||'').trim()}));
          const primary=document.querySelector('.sharing-primary');
          return {primary:(primary?.textContent||'').trim(),chip:(document.querySelector('.sharing-detail-head .chip')?.textContent||'').trim(),receipt:{text:(document.querySelector('.sharing-receipt')?.textContent||'').trim(),state:document.querySelector('.sharing-receipt')?.dataset.state},rows,focusOnPrimary:document.activeElement===primary};
        });
        if(partial.primary!=='重试未完成的连接')stateReport.issues.push({type:'partial',severity:'hard',detail:'primary is "'+partial.primary+'"'});
        if(partial.chip!=='有待重试')stateReport.issues.push({type:'partial',severity:'hard',detail:'detail chip is "'+partial.chip+'"'});
        if(partial.receipt.state!=='error')stateReport.issues.push({type:'partial',severity:'hard',detail:'receipt state is "'+partial.receipt.state+'"'});
        const failed=partial.rows.filter(row=>row.state==='error');
        if(failed.length!==1||failed[0].kind!=='codex'||failed[0].word!=='需要重试')stateReport.issues.push({type:'partial',severity:'hard',detail:'failed rows: '+JSON.stringify(partial.rows)});
        const saved=partial.rows.filter(row=>row.state==='saved'||row.state==='connected');
        if(saved.length!==3)stateReport.issues.push({type:'partial',severity:'hard',detail:'expected 3 saved clients, found '+saved.length});
        if(!partial.focusOnPrimary)stateReport.issues.push({type:'partial',severity:'hard',detail:'focus was lost after the failed share action'});
      }
      // Retrying the missing client completes the project and restores focus.
      if(state.name==='integration-retry'&&!failure){
        const retried=await page.evaluate(()=>{
          const rows=[...document.querySelectorAll('#sharing-clients-list > .sharing-client')].filter(row=>['codex','dsh','zcode','claude'].includes(row.dataset.client||'')).map(row=>row.dataset.state);
          const primary=document.querySelector('.sharing-primary');
          return {primary:(primary?.textContent||'').trim(),chip:(document.querySelector('.sharing-detail-head .chip')?.textContent||'').trim(),receiptState:document.querySelector('.sharing-receipt')?.dataset.state,unsaved:rows.filter(state=>state!=='saved'&&state!=='connected'),focusOnPrimary:document.activeElement===primary};
        });
        if(retried.primary!=='去看看对话记录')stateReport.issues.push({type:'retry',severity:'hard',detail:'primary is "'+retried.primary+'"'});
        if(retried.unsaved.length)stateReport.issues.push({type:'retry',severity:'hard',detail:'clients still unsaved: '+retried.unsaved.join(',')});
        if(retried.chip!=='已连 4 个')stateReport.issues.push({type:'retry',severity:'hard',detail:'detail chip is "'+retried.chip+'"'});
        if(retried.receiptState!=='success')stateReport.issues.push({type:'retry',severity:'hard',detail:'receipt state is "'+retried.receiptState+'"'});
        if(!retried.focusOnPrimary)stateReport.issues.push({type:'retry',severity:'hard',detail:'focus was lost after retry'});
      }
      // Enabling sharing configures every discovered client and offers records.
      if(state.name==='integration-share-flow'&&!failure){
        const shared=await page.evaluate(()=>{
          const rows=[...document.querySelectorAll('#sharing-clients-list > .sharing-client')].filter(row=>['codex','dsh','zcode','claude'].includes(row.dataset.client||'')).map(row=>({kind:row.dataset.client,state:row.dataset.state,word:(row.querySelector('.sharing-client-word')?.textContent||'').trim()}));
          return {primary:(document.querySelector('.sharing-primary')?.textContent||'').trim(),busy:document.querySelector('.sharing-primary')?.getAttribute('aria-busy'),chip:(document.querySelector('.sharing-detail-head .chip')?.textContent||'').trim(),receipt:{text:(document.querySelector('.sharing-receipt')?.textContent||'').trim(),state:document.querySelector('.sharing-receipt')?.dataset.state},copyHidden:Boolean(document.querySelector('.sharing-copy')?.hidden),rows};
        });
        if(shared.primary!=='去看看对话记录')stateReport.issues.push({type:'share-flow',severity:'hard',detail:'primary button ended as "'+shared.primary+'"'});
        if(shared.copyHidden)stateReport.issues.push({type:'share-flow',severity:'hard',detail:'copy prompt stayed hidden after sharing'});
        if(shared.rows.length!==4)stateReport.issues.push({type:'share-flow',severity:'hard',detail:'expected 4 client rows, found '+shared.rows.length});
        const unsaved=shared.rows.filter(row=>row.state!=='saved'&&row.state!=='connected');
        if(unsaved.length)stateReport.issues.push({type:'share-flow',severity:'hard',detail:'clients not configured: '+unsaved.map(row=>row.kind+':'+row.state+'/'+row.word).join(', ')});
        if(shared.receipt.state!=='success')stateReport.issues.push({type:'share-flow',severity:'hard',detail:'receipt is not success: '+shared.receipt.text});
        if(shared.chip!=='已连 4 个')stateReport.issues.push({type:'share-flow',severity:'hard',detail:'detail chip is "'+shared.chip+'"'});
        if(shared.primary!=='去看看对话记录'||!shared.rows.length)stateReport.debug=await page.evaluate(()=>({url:location.href,detail:document.querySelector('#sharing-detail')?.innerHTML.slice(0,400),selected:(document.querySelector('.sharing-project[aria-pressed="true"] .sharing-project-name')?.textContent||'').trim(),primaryCount:document.querySelectorAll('.sharing-primary').length}));
      }
      // Copying the continuation prompt confirms and puts the project digest on the clipboard.
      if(state.name==='integration-copy-prompt'&&!failure){
        const copied=await page.evaluate(async()=>{let clipboard='';try{clipboard=await navigator.clipboard.readText();}catch{}return {feedback:(document.querySelector('.sharing-copy-feedback')?.textContent||'').trim(),clipboard};});
        if(!/已复制前情提示/.test(copied.feedback))stateReport.issues.push({type:'copy-prompt',severity:'hard',detail:'copy prompt feedback is "'+copied.feedback+'"'});
        if(browserName==='chromium'&&!copied.clipboard.includes('这是「示例项目」'))stateReport.issues.push({type:'copy-prompt',severity:'hard',detail:'clipboard does not hold the project digest'});
      }
      // Rechecking must keep the completed state intact.
      if(state.name==='integration-recheck'&&!failure){
        const rechecked=await page.evaluate(()=>({primary:(document.querySelector('.sharing-primary')?.textContent||'').trim(),error:(document.querySelector('.sharing-receipt')?.textContent||'').includes('暂时')}));
        if(rechecked.primary!=='去看看对话记录')stateReport.issues.push({type:'recheck',severity:'hard',detail:'recheck changed primary to "'+rechecked.primary+'"'});
      }
      // The records action lands on the filtered library view for this project.
      if(state.name==='integration-share-read'&&!failure){
        const records=await page.evaluate(()=>({url:location.search,rows:document.querySelectorAll('.session-item').length,title:(document.querySelector('h1')?.textContent||'').trim()}));
        if(!/group=/.test(records.url))stateReport.issues.push({type:'records',severity:'hard',detail:'URL is '+records.url});
        if(!records.rows)stateReport.issues.push({type:'records',severity:'hard',detail:'project records list is empty'});
        if(records.title!=='对话与续聊')stateReport.issues.push({type:'records',severity:'hard',detail:'page heading is "'+records.title+'"'});
      }
      // The search empty state offers exactly one clear action, beside the field.
      // Chat hits and title matches are grouped and counted consistently.
      if(state.name==='library-search-hits'&&!failure){
        const grouped=await page.evaluate(()=>({
          hits:document.querySelectorAll('.search-result').length,
          kinds:document.querySelectorAll('.search-result .hit-kind').length,
          headings:[...document.querySelectorAll('.session-list .result-label')].map(element=>(element.textContent||'').trim()),
          announce:(document.querySelector('.search-announcer')?.textContent||'').trim()
        }));
        if(!grouped.hits)stateReport.issues.push({type:'search-group',severity:'hard',detail:'no chat hits rendered'});
        if(grouped.kinds!==grouped.hits)stateReport.issues.push({type:'search-group',severity:'hard',detail:'hit kind labels missing ('+grouped.kinds+'/'+grouped.hits+')'});
        if(!grouped.headings.some(text=>/^聊天内容（/.test(text)))stateReport.issues.push({type:'search-group',severity:'hard',detail:'chat heading lacks a count: '+JSON.stringify(grouped.headings)});
        if(!/条聊天内容/.test(grouped.announce))stateReport.issues.push({type:'search-group',severity:'hard',detail:'announcement is "'+grouped.announce+'"'});
      }
      if(state.name==='library-search-title-only'&&!failure){
        const grouped=await page.evaluate(()=>({
          hits:document.querySelectorAll('.search-result').length,
          headings:[...document.querySelectorAll('.session-list .result-label')].map(element=>(element.textContent||'').trim()),
          rows:document.querySelectorAll('.session-item').length,
          announce:(document.querySelector('.search-announcer')?.textContent||'').trim()
        }));
        if(!grouped.rows)stateReport.issues.push({type:'search-group',severity:'hard',detail:'title search returned no sessions'});
        if(grouped.hits)stateReport.issues.push({type:'search-group',severity:'hard',detail:'title-only search rendered chat hits'});
        if(!grouped.headings.some(text=>text==='相关会话'))stateReport.issues.push({type:'search-group',severity:'hard',detail:'missing 相关会话 heading: '+JSON.stringify(grouped.headings)});
        if(!/段相关会话/.test(grouped.announce))stateReport.issues.push({type:'search-group',severity:'hard',detail:'announcement is "'+grouped.announce+'"'});
      }
      if(state.name==='library-search-mixed'&&!failure){
        const grouped=await page.evaluate(()=>({
          hits:document.querySelectorAll('.search-result').length,
          rows:document.querySelectorAll('.session-item').length,
          headings:[...document.querySelectorAll('.session-list .result-label')].map(element=>(element.textContent||'').trim()),
          announce:(document.querySelector('.search-announcer')?.textContent||'').trim()
        }));
        if(!grouped.hits||!grouped.rows)stateReport.issues.push({type:'search-group',severity:'hard',detail:'mixed query lost a group ('+grouped.hits+' hits, '+grouped.rows+' rows)'});
        if(!grouped.headings.some(text=>/^聊天内容/.test(text))||!grouped.headings.some(text=>text==='相关会话'))stateReport.issues.push({type:'search-group',severity:'hard',detail:'mixed groups are '+JSON.stringify(grouped.headings)});
        if(!/条聊天内容/.test(grouped.announce)||!/段相关会话/.test(grouped.announce))stateReport.issues.push({type:'search-group',severity:'hard',detail:'announcement is "'+grouped.announce+'"'});
      }
      if(state.name==='library-search-empty'&&!failure){
        const actions=await page.evaluate(()=>({clearButtons:[...document.querySelectorAll('button')].filter(button=>/清空搜索/.test(button.textContent||'')).length,clearVisible:Boolean(document.querySelector('.search-clear')&&!document.querySelector('.search-clear').hidden)}));
        if(actions.clearButtons!==1)stateReport.issues.push({type:'search-empty',severity:'hard',detail:'expected 1 clear-search action, found '+actions.clearButtons});
        if(!actions.clearVisible)stateReport.issues.push({type:'search-empty',severity:'hard',detail:'the inline clear control did not appear'});
      }
      // The inline clear control restores the catalog and re-shows the shortcut hint.
      if(state.name==='library-search-clear'&&!failure){
        const cleared=await page.evaluate(()=>({value:document.querySelector('#session-search')?.value,rows:document.querySelectorAll('.session-item').length,kbdHidden:Boolean(document.querySelector('.search-wrap kbd')?.hidden),clearHidden:Boolean(document.querySelector('.search-clear')?.hidden),url:location.search}));
        if(cleared.value!=='')stateReport.issues.push({type:'search-clear',severity:'hard',detail:'search value is "'+cleared.value+'"'});
        if(!cleared.rows)stateReport.issues.push({type:'search-clear',severity:'hard',detail:'clearing the search left the catalog empty'});
        if(cleared.kbdHidden)stateReport.issues.push({type:'search-clear',severity:'hard',detail:'shortcut hint did not come back'});
        if(!cleared.clearHidden)stateReport.issues.push({type:'search-clear',severity:'hard',detail:'clear control stayed visible'});
        if(/[?&]q=/.test(cleared.url))stateReport.issues.push({type:'search-clear',severity:'hard',detail:'URL still carries q: '+cleared.url});
      }
      // Message Markdown keeps hierarchy, scrollable regions and rich blocks intact.
      if(state.name==='library-markdown-typography'&&!failure){
        const typo=await page.evaluate(()=>{
          const body=document.querySelector('.message.assistant .message-body');
          if(!body)return null;
          const headings=[...body.querySelectorAll('h1,h2,h3,h4,h5,h6')].map(element=>Number(element.tagName.slice(1)));
          let jumps=false;for(let index=1;index<headings.length;index++)if(headings[index]-headings[index-1]>1)jumps=true;
          const tables=[...body.querySelectorAll('.md-table')];
          const wide=tables.find(element=>element.scrollWidth>element.clientWidth+4)||null;
          const pres=[...body.querySelectorAll('.md-code pre')];
          const long=pres.find(element=>element.scrollWidth>element.clientWidth+4)||null;
          const quotes=[...body.querySelectorAll('blockquote')];
          const nestedQuote=quotes.some(quote=>quote.querySelector('blockquote'));
          const checkboxes=[...body.querySelectorAll('.md-task input')];
          return {
            headingCount:headings.length,headingLevels:headings,jumps,
            tableRegions:tables.filter(table=>table.getAttribute('role')==='region'&&table.tabIndex===0&&/横向滚动/.test(table.getAttribute('aria-label')||'')).length,
            wideTable:Boolean(wide),
            codeRegions:pres.filter(pre=>pre.getAttribute('role')==='region'&&pre.tabIndex===0).length,
            longCode:Boolean(long),
            quotes:quotes.length,nestedQuote,
            nestedLists:body.querySelectorAll('li ul, li ol').length,
            taskBoxes:checkboxes.length,
            taskLabelsOk:checkboxes.every(box=>box.disabled&&['已完成','未完成'].includes(box.getAttribute('aria-label')||'')),
            quoteBorder:quotes.length?parseFloat(getComputedStyle(quotes[0]).borderInlineStartWidth)||parseFloat(getComputedStyle(quotes[0]).borderLeftWidth):0,
            pageOverflow:document.documentElement.scrollWidth>innerWidth+1
          };
        });
        if(!typo)stateReport.issues.push({type:'markdown',severity:'hard',detail:'assistant message did not render'});
        else{
          if(typo.jumps)stateReport.issues.push({type:'markdown',severity:'hard',detail:'markdown headings jump levels'});
          if(typo.headingCount<3||typo.headingCount!==new Set(typo.headingLevels).size)stateReport.issues.push({type:'markdown',severity:'hard',detail:'expected three distinct heading levels, found '+JSON.stringify(typo.headingLevels)});
          if(!typo.wideTable)stateReport.issues.push({type:'markdown',severity:'hard',detail:'wide table is not scrollable'});
          if(typo.tableRegions<2)stateReport.issues.push({type:'markdown',severity:'hard',detail:'table scroll regions lack role/label/tabindex ('+typo.tableRegions+')'});
          if(!typo.longCode)stateReport.issues.push({type:'markdown',severity:'hard',detail:'long code line is not scrollable'});
          if(typo.codeRegions<2)stateReport.issues.push({type:'markdown',severity:'hard',detail:'code regions lack role/tabindex ('+typo.codeRegions+')'});
          if(typo.quotes<2||!typo.nestedQuote)stateReport.issues.push({type:'markdown',severity:'hard',detail:'blockquotes are missing or not nested'});
          if(typo.quoteBorder<1)stateReport.issues.push({type:'markdown',severity:'hard',detail:'blockquote has no rule'});
          if(typo.nestedLists<1)stateReport.issues.push({type:'markdown',severity:'hard',detail:'nested lists are missing'});
          if(typo.taskBoxes!==2||!typo.taskLabelsOk)stateReport.issues.push({type:'markdown',severity:'hard',detail:'task list checkboxes are incomplete'});
          if(typo.pageOverflow)stateReport.issues.push({type:'markdown',severity:'hard',detail:'wide markdown overflowed the page'});
          const images=await page.evaluate(()=>{
            const media=document.querySelector('#history .message.assistant .md-image-media');
            const card=document.querySelector('#history .message.assistant .md-image-card');
            const link=card?.querySelector('a');
            return {media:media?{alt:media.getAttribute('alt')||'',src:(media.getAttribute('src')||'').slice(0,20)}:null,card:card?{alt:(card.querySelector('.md-image-alt')?.textContent||'').trim(),label:(card.querySelector('.md-image-label')?.textContent||'').trim(),href:link?.getAttribute('href')||'',rel:link?.getAttribute('rel')||'',target:link?.getAttribute('target')||''}:null,fallback:document.querySelectorAll('#history .md-image').length};
          });
          if(!images.media||!images.media.alt||!images.media.src.startsWith('data:image/'))stateReport.issues.push({type:'markdown',severity:'hard',detail:'inline data image did not render with alt'});
          if(!images.card||!images.card.alt||images.card.label!=='图片')stateReport.issues.push({type:'markdown',severity:'hard',detail:'remote image placeholder is incomplete'});
          else if(!images.card.href.startsWith('https://')||images.card.rel!=='noopener noreferrer'||images.card.target!=='_blank')stateReport.issues.push({type:'markdown',severity:'hard',detail:'remote image link is unsafe'});
          if(images.fallback<2)stateReport.issues.push({type:'markdown',severity:'hard',detail:'expected two image blocks, found '+images.fallback});
        }
      }
      // Day labels split the catalog and stay available to screen readers.
      if(state.name==='library-day-groups'&&!failure){
        const days=await page.evaluate(()=>[...document.querySelectorAll('.day-label')].map(element=>({text:(element.textContent||'').trim(),hidden:element.getAttribute('aria-hidden')})));
        const labels=days.map(day=>day.text);
        if(!labels.includes('今天')||!labels.includes('昨天'))stateReport.issues.push({type:'day-groups',severity:'hard',detail:'day labels are '+JSON.stringify(labels)});
        if(new Set(labels.slice(1)).size!==labels.slice(1).length)stateReport.issues.push({type:'day-groups',severity:'hard',detail:'a day label repeats: '+JSON.stringify(labels)});
        if(days.some(day=>day.hidden==='true'))stateReport.issues.push({type:'day-groups',severity:'hard',detail:'day labels are hidden from assistive tech'});
      }
      // Untitled sessions fold away and open from the keyboard.
      if(state.name==='library-quiet-fold'&&!failure){
        const quiet=await page.evaluate(()=>{const fold=document.querySelector('.quiet-fold'),summary=fold?.querySelector('summary');return {found:Boolean(fold),label:(summary?.textContent||'').trim(),open:Boolean(fold?.open),rows:fold?.querySelectorAll('.session-item').length||0,focused:document.activeElement===summary};});
        if(!quiet.found)stateReport.issues.push({type:'quiet-fold',severity:'hard',detail:'quiet fold was not rendered'});
        else if(!quiet.open||quiet.focused===false)stateReport.issues.push({type:'quiet-fold',severity:'hard',detail:'Enter did not open the quiet fold / keep focus'});
        else if(!/未命名或子代理会话/.test(quiet.label))stateReport.issues.push({type:'quiet-fold',severity:'hard',detail:'quiet fold label is "'+quiet.label+'"'});
        else if(quiet.rows<2)stateReport.issues.push({type:'quiet-fold',severity:'hard',detail:'quiet fold holds '+quiet.rows+' rows'});
      }
      // The catalog shows a skeleton while loading and swaps it for real rows.
      if(state.name==='library-skeleton'&&!failure){
        const loading=await page.evaluate(()=>globalThis.__skeleton);
        if(!loading?.skeleton)stateReport.issues.push({type:'skeleton',severity:'hard',detail:'no loading skeleton appeared'});
        else{
          if(loading.during.rows)stateReport.issues.push({type:'skeleton',severity:'hard',detail:'skeleton rendered alongside real rows'});
          if(loading.during.hidden!=='true')stateReport.issues.push({type:'skeleton',severity:'hard',detail:'skeleton is not hidden from assistive tech'});
          if(loading.after.skeleton)stateReport.issues.push({type:'skeleton',severity:'hard',detail:'skeleton stayed after loading'});
          if(!loading.after.rows)stateReport.issues.push({type:'skeleton',severity:'hard',detail:'real rows never replaced the skeleton'});
        }
      }
      // The source popover is operable from the keyboard alone.
      if(state.name==='library-source-picker-keyboard'&&!failure){
        const picker=await page.evaluate(()=>{const menu=document.querySelector('#source-menu'),trigger=document.querySelector('.source-picker-trigger');return {label:(document.querySelector('.source-picker-label')?.textContent||'').trim(),source:new URLSearchParams(location.search).get('source'),open:Boolean(menu?.matches(':popover-open')),focusOnTrigger:document.activeElement===trigger,rows:document.querySelectorAll('.session-item').length};});
        if(picker.label!=='DSH')stateReport.issues.push({type:'source-picker',severity:'hard',detail:'keyboard choice set label "'+picker.label+'"'});
        if(picker.source!=='dsh')stateReport.issues.push({type:'source-picker',severity:'hard',detail:'URL source is '+picker.source});
        if(picker.open)stateReport.issues.push({type:'source-picker',severity:'hard',detail:'popover stayed open after Enter'});
        if(!picker.focusOnTrigger)stateReport.issues.push({type:'source-picker',severity:'hard',detail:'focus did not return to the trigger'});
        if(!picker.rows)stateReport.issues.push({type:'source-picker',severity:'hard',detail:'filtered catalog is empty'});
      }
      if(state.name==='library-source-picker-escape'&&!failure){
        const escaped=await page.evaluate(()=>{const menu=document.querySelector('#source-menu'),trigger=document.querySelector('.source-picker-trigger');return {open:Boolean(menu?.matches(':popover-open')),focusOnTrigger:document.activeElement===trigger,source:new URLSearchParams(location.search).get('source')};});
        if(escaped.open)stateReport.issues.push({type:'source-picker',severity:'hard',detail:'Escape left the source popover open'});
        if(!escaped.focusOnTrigger)stateReport.issues.push({type:'source-picker',severity:'hard',detail:'Escape did not return focus to the trigger'});
        if(escaped.source)stateReport.issues.push({type:'source-picker',severity:'hard',detail:'Escape changed the source filter to '+escaped.source});
      }
      // Catalog search snippets must read as plain text, never raw markdown.
      if(state.name==='library-search-hits'&&!failure){
        const raw=await page.evaluate(()=>[...document.querySelectorAll('.search-result p')].map(element=>(element.textContent||'').trim()).find(text=>/\||\*\*|```|^\s*#|\[[ xX]\]/.test(text)));
        if(raw)stateReport.issues.push({type:'snippet',severity:'hard',detail:'catalog snippet shows raw markdown: '+raw.slice(0,60)});
        const marks=await page.evaluate(()=>document.querySelectorAll('.search-result mark').length);
        if(!marks)stateReport.issues.push({type:'snippet',severity:'hard',detail:'catalog search hit has no highlighted match'});
        const pane=await page.evaluate(()=>({title:(document.querySelector('#detail h2')?.textContent||'').trim(),text:(document.querySelector('#detail')?.textContent||'').trim()}));
        if(/没有找到会话/.test(pane.text))stateReport.issues.push({type:'snippet',severity:'hard',detail:'detail pane says nothing was found while hits are listed'});
      }
      // Tool logs must appear when the reader option is enabled.
      if(state.name==='library-tool-logs'&&!failure){
        const logs=await page.evaluate(()=>({tools:document.querySelectorAll('.message.tool').length,detail:Boolean(document.querySelector('.message.tool details')),caption:(document.querySelector('.history-caption')?.textContent||'').trim()}));
        if(!logs.tools)stateReport.issues.push({type:'tool-logs',severity:'hard',detail:'enabling tool logs showed no tool record ('+logs.caption+')'});
      }
      // Copy feedback is announced through the permanent live region.
      if(state.name==='toast-announce'&&!failure){
        const announced=await page.evaluate(()=>globalThis.__toastAnnounce);
        if(!announced?.shown?.announcer)stateReport.issues.push({type:'announce',severity:'hard',detail:'live region is empty after copying'});
        else if(!/已复制/.test(announced.shown.announcer))stateReport.issues.push({type:'announce',severity:'hard',detail:'live region says "'+announced.shown.announcer+'"'});
        if(!announced.shown.toastVisible||announced.shown.toastAriaHidden!=='true')stateReport.issues.push({type:'announce',severity:'hard',detail:'visual toast is not shown as decorative'});
        if(!announced.later.toastHidden)stateReport.issues.push({type:'announce',severity:'hard',detail:'toast did not hide after 5 seconds'});
        if(!announced.later.announcer)stateReport.issues.push({type:'announce',severity:'hard',detail:'announcement disappeared with the toast'});
      }
      // Every copy surface names its action the same way.
      if(state.name==='copy-labels'&&!failure){
        const labels=await page.evaluate(()=>globalThis.__copyLabels);
        if(!labels?.reader.includes('复制链接'))stateReport.issues.push({type:'copy',severity:'hard',detail:'reader copy button says "'+labels?.reader+'"'});
        if(labels?.handoff!=='复制前情')stateReport.issues.push({type:'copy',severity:'hard',detail:'handoff button says "'+labels?.handoff+'"'});
        if(labels?.pane!=='续聊')stateReport.issues.push({type:'copy',severity:'hard',detail:'handoff region says "'+labels?.pane+'"'});
        if(!/复制/.test(labels?.rowCopy||''))stateReport.issues.push({type:'copy',severity:'hard',detail:'row copy aria-label is "'+labels?.rowCopy+'"'});
      }
      // An unauthenticated browser gets a complete explanation and recovery steps.
      if(state.name==='access-required-screen'&&!failure){
        const access=await page.evaluate(()=>({
          authorized:document.body.dataset.authorized,
          h1:(document.querySelector('#page-title')?.textContent||'').trim(),
          body:(document.querySelector('#workspace')?.textContent||'').replace(/\s+/g,' ').trim(),
          notice:(document.querySelector('.notice')?.textContent||'').trim(),
          command:Boolean([...document.querySelectorAll('#workspace button')].find(button=>/复制启动命令/.test(button.textContent||''))),
          status:(document.querySelector('#connection')?.textContent||'').trim()
        }));
        if(access.authorized!=='false')stateReport.issues.push({type:'access',severity:'hard',detail:'page kept an authorized state'});
        if(access.h1!=='连接本机会话中心')stateReport.issues.push({type:'access',severity:'hard',detail:'heading is "'+access.h1+'"'});
        if(!/尚未连接 Sessora/.test(access.body))stateReport.issues.push({type:'access',severity:'hard',detail:'no connection explanation'});
        if(!/30 天/.test(access.body))stateReport.issues.push({type:'access',severity:'hard',detail:'cookie lifetime is not explained'});
        if(!/设置 → 使用帮助 → 复制浏览器访问链接/.test(access.notice))stateReport.issues.push({type:'access',severity:'hard',detail:'recovery instructions are "'+access.notice+'"'});
        if(!access.command)stateReport.issues.push({type:'access',severity:'hard',detail:'copy-start-command action is missing'});
        if(!access.status.includes('尚未授权'))stateReport.issues.push({type:'access',severity:'hard',detail:'connection status is "'+access.status+'"'});
        if(width>=1000){
          const geometry=await page.evaluate(()=>{const workspace=document.querySelector('#workspace')?.getBoundingClientRect(),content=document.querySelector('#workspace .empty')?.getBoundingClientRect();return workspace&&content?{gap:Math.abs((content.top+content.bottom)/2-(workspace.top+workspace.bottom)/2)}:null;});
          if(geometry&&geometry.gap>48)stateReport.issues.push({type:'access',severity:'hard',detail:'content is not vertically centred (off by '+Math.round(geometry.gap)+'px)'});
        }
      }
      // The skip link moves focus to the workspace.
      if(state.name==='skip-link'&&!failure){
        const skipped=await page.evaluate(()=>globalThis.__skip);
        stateReport.debug=skipped;
        if(skipped?.after?.id!=='workspace')stateReport.issues.push({type:'skip-link',severity:'hard',detail:'focus went to '+skipped?.after?.tag+'#'+skipped?.after?.id});
      }
      // Failed loads explain themselves and recover through their retry action.
      if(state.name==='boot-error-recovery'&&!failure){
        const recovery=await page.evaluate(()=>globalThis.__bootRecovery);
        if(!recovery?.before?.error||!recovery.before.message)stateReport.issues.push({type:'recovery',severity:'hard',detail:'boot error banner did not appear'});
        if(recovery?.after?.error)stateReport.issues.push({type:'recovery',severity:'hard',detail:'boot error banner survived the retry'});
        if(!recovery?.after?.rows)stateReport.issues.push({type:'recovery',severity:'hard',detail:'boot retry did not load the catalog'});
        if(recovery?.after?.focused!=='page-title')stateReport.issues.push({type:'recovery',severity:'hard',detail:'focus was not moved after boot recovery ('+recovery?.after?.focused+')'});
      }
      if(state.name==='library-error-recovery'&&!failure){
        const recovery=await page.evaluate(()=>globalThis.__libraryRecovery);stateReport.debug=recovery;
        if(!recovery?.before?.error||!recovery.before.retry)stateReport.issues.push({type:'recovery',severity:'hard',detail:'catalog error panel did not appear'});
        if(recovery?.after?.error)stateReport.issues.push({type:'recovery',severity:'hard',detail:'catalog error panel survived the retry'});
        if(!recovery?.after?.rows)stateReport.issues.push({type:'recovery',severity:'hard',detail:'catalog retry did not load sessions'});
        if(!String(recovery?.after?.focused||'').includes('session-open'))stateReport.issues.push({type:'recovery',severity:'hard',detail:'focus did not reach a session row after recovery'});
      }
      if(state.name==='settings-error-recovery'&&!failure){
        const recovery=await page.evaluate(()=>globalThis.__settingsRecovery);stateReport.debug=recovery;
        if(!recovery?.before?.error||!recovery.before.retry)stateReport.issues.push({type:'recovery',severity:'hard',detail:'settings error panel did not appear'});
        if(recovery?.after?.error)stateReport.issues.push({type:'recovery',severity:'hard',detail:'settings error panel survived the retry'});
        if(!recovery?.after?.rows)stateReport.issues.push({type:'recovery',severity:'hard',detail:'settings retry did not load sources'});
        if(recovery?.after?.focused!=='page-title')stateReport.issues.push({type:'recovery',severity:'hard',detail:'focus was not moved after settings recovery'});
      }
      // Bad or oversized route parameters degrade to the normal pages.
      if(state.name==='route-invalid-view'&&!failure){
        const route=await page.evaluate(()=>({h1:(document.querySelector('#page-title')?.textContent||'').trim(),library:Boolean(document.querySelector('.library'))}));
        if(route.h1!=='对话与续聊')stateReport.issues.push({type:'route',severity:'hard',detail:'invalid view landed on "'+route.h1+'"'});
        if(!route.library)stateReport.issues.push({type:'route',severity:'hard',detail:'invalid view did not render the library page'});
      }
      if(state.name==='route-invalid-source'&&!failure){
        const route=await page.evaluate(()=>({label:(document.querySelector('.source-picker-label')?.textContent||'').trim(),source:new URLSearchParams(location.search).get('source'),rows:document.querySelectorAll('.session-item').length}));
        if(route.label!=='全部来源'||route.source)stateReport.issues.push({type:'route',severity:'hard',detail:'unknown source was not dropped (label "'+route.label+'", url '+route.source+')'});
        if(!route.rows)stateReport.issues.push({type:'route',severity:'hard',detail:'unknown source emptied the catalog'});
      }
      if(state.name==='route-invalid-uid'&&!failure){
        const route=await page.evaluate(()=>({h1:(document.querySelector('#page-title')?.textContent||'').trim(),reader:Boolean(document.querySelector('.detail-title'))||Boolean(document.querySelector('#detail .empty')),error:Boolean(document.querySelector('.catalog-error'))}));
        if(route.h1!=='对话与续聊')stateReport.issues.push({type:'route',severity:'hard',detail:'invalid uid landed on "'+route.h1+'"'});
        if(!route.reader)stateReport.issues.push({type:'route',severity:'hard',detail:'invalid uid rendered no reader or empty state'});
        if(route.error)stateReport.issues.push({type:'route',severity:'hard',detail:'invalid uid triggered a catalog error panel'});
      }
      if(state.name==='route-invalid-q'&&!failure){
        const route=await page.evaluate(()=>({value:document.querySelector('#session-search')?.value||'',length:Array.from(document.querySelector('#session-search')?.value||'').length,h1:(document.querySelector('#page-title')?.textContent||'').trim()}));
        if(route.h1!=='对话与续聊')stateReport.issues.push({type:'route',severity:'hard',detail:'oversized q landed on "'+route.h1+'"'});
        if(route.length>256)stateReport.issues.push({type:'route',severity:'hard',detail:'oversized q was not capped ('+route.length+')'});
        if(route.length!==256||!/^x+$/.test(route.value))stateReport.issues.push({type:'route',severity:'hard',detail:'oversized q was not preserved at the cap ('+route.length+', "'+route.value.slice(0,8)+'…")'});
      }
      // A project/source combination without sessions explains itself and offers recovery.
      if(state.name==='library-filter-empty-combo'&&!failure){
        const empty=await page.evaluate(()=>globalThis.__filterEmpty);
        if(!empty)stateReport.issues.push({type:'empty-filter',severity:'hard',detail:'empty-filter state did not run'});
        else{
          if(!/这个来源下还没有会话/.test(empty.catalog))stateReport.issues.push({type:'empty-filter',severity:'hard',detail:'catalog copy is "'+empty.catalog+'"'});
          if(!/这个项目下这个来源还没有会话/.test(empty.detail))stateReport.issues.push({type:'empty-filter',severity:'hard',detail:'detail copy is "'+empty.detail+'"'});
          if(!empty.action)stateReport.issues.push({type:'empty-filter',severity:'hard',detail:'no clear-filter action in the detail pane'});
          if(empty.error)stateReport.issues.push({type:'empty-filter',severity:'hard',detail:'empty filter showed a catalog error'});
        }
      }
      // The tool-log preference survives a reload.
      if(state.name==='library-tool-logs-persist'&&!failure){
        const persist=await page.evaluate(()=>globalThis.__toolPersist);
        if(!persist?.checked)stateReport.issues.push({type:'tool-logs',severity:'hard',detail:'tool-log preference was not restored'});
        if(!persist?.tools)stateReport.issues.push({type:'tool-logs',severity:'hard',detail:'restored preference did not show tool records'});
      }
      // A left-edge swipe returns from the reader on touch-sized screens.
      if(state.name==='library-swipe-back'&&!failure&&width<=700){
        const swipe=await page.evaluate(()=>globalThis.__swipe);
        if(!swipe?.result?.opened)stateReport.issues.push({type:'swipe',severity:'hard',detail:'reader did not open before the swipe'});
        else{
          if(swipe.after.open)stateReport.issues.push({type:'swipe',severity:'hard',detail:'left-edge swipe did not leave the reader'});
          if(!swipe.after.catalogVisible)stateReport.issues.push({type:'swipe',severity:'hard',detail:'catalog stayed hidden after the swipe'});
          if(!swipe.after.focused)stateReport.issues.push({type:'swipe',severity:'hard',detail:'focus did not return to the selected row after the swipe'});
        }
      }
      // Enter opens the options sheet; Escape closes it and returns focus to 更多.
      if(state.name==='library-options-keyboard'&&!failure){
        const options=await page.evaluate(()=>globalThis.__optionsKeyboard);
        if(!options?.opened?.open)stateReport.issues.push({type:'options',severity:'hard',detail:'Enter did not open the options sheet'});
        if(options?.closed?.open)stateReport.issues.push({type:'options',severity:'hard',detail:'Escape did not close the options sheet'});
        else if(!options?.closed?.focusedSummary)stateReport.issues.push({type:'options',severity:'hard',detail:'Escape did not return focus to 更多'});
      }
      // Clicking the scrim closes the options sheet and returns focus to 更多.
      if(state.name==='library-options-scrim-close'&&!failure&&width<=700){
        const closed=await page.evaluate(()=>({open:Boolean(document.querySelector('.conversation-info')?.open),scrim:Boolean(document.querySelector('.options-scrim')),focused:document.activeElement===document.querySelector('.conversation-info summary')}));
        if(closed.open||closed.scrim)stateReport.issues.push({type:'options',severity:'hard',detail:'scrim click left the options sheet open'});
        if(!closed.focused)stateReport.issues.push({type:'options',severity:'hard',detail:'scrim close did not return focus to 更多'});
      }
      // Dense tool logs render, stay reachable and never overflow the page.
      if(state.name==='library-many-tools'&&!failure){
        const dense=await page.evaluate(()=>({tools:document.querySelectorAll('#history .message.tool').length,overflow:document.documentElement.scrollWidth>innerWidth+1,history:document.querySelector('#history')?.scrollHeight||0}));
        if(dense.tools<8)stateReport.issues.push({type:'dense-tools',severity:'hard',detail:'only '+dense.tools+' tool records rendered'});
        if(dense.overflow)stateReport.issues.push({type:'dense-tools',severity:'hard',detail:'dense tool logs overflowed the page'});
        if(!dense.history)stateReport.issues.push({type:'dense-tools',severity:'hard',detail:'history pane did not scroll'});
      }
      // A 12,000-character token wraps instead of forcing horizontal scrolling.
      if(state.name==='library-huge-token'&&!failure){
        const huge=await page.evaluate(()=>{
          const body=document.querySelector('#history .message.assistant .message-body');
          if(!body)return null;
          const style=getComputedStyle(body);
          return {length:(body.textContent||'').length,overflow:style.overflowWrap||style.wordWrap,pageOverflow:document.documentElement.scrollWidth>innerWidth+1,bodyOverflow:body.scrollWidth>body.clientWidth+1};
        });
        if(!huge)stateReport.issues.push({type:'huge-text',severity:'hard',detail:'huge message did not render'});
        else{
          if(huge.length<10000)stateReport.issues.push({type:'huge-text',severity:'hard',detail:'message was truncated to '+huge.length});
          if(huge.overflow!=='anywhere'&&huge.overflow!=='break-word')stateReport.issues.push({type:'huge-text',severity:'hard',detail:'message does not wrap ('+huge.overflow+')'});
          if(huge.pageOverflow||huge.bodyOverflow)stateReport.issues.push({type:'huge-text',severity:'hard',detail:'huge message overflowed horizontally'});
        }
      }
      // First-run empty states sit in the middle of the available page area.
      if(emptyScenario&&state.name.startsWith('first-run-')&&!failure){
        const empty=await page.evaluate(()=>{
          const node=document.querySelector('#detail .empty')||document.querySelector('.sharing-empty')||document.querySelector('#workspace .empty:not(.catalog-empty)');
          if(!node)return null;
          const area=(node.closest('#detail')||document.querySelector('#workspace')).getBoundingClientRect();
          const box=node.getBoundingClientRect();
          return {horizontal:Math.abs((box.left+box.right)/2-(area.left+area.right)/2),vertical:Math.abs((box.top+box.bottom)/2-(area.top+area.bottom)/2)};
        }).catch(()=>null);
        if(empty&&empty.horizontal>12)stateReport.issues.push({type:'empty-align',severity:'hard',detail:'empty state is '+Math.round(empty.horizontal)+'px off centre'});
      }
      if(state.name==='visual-consistency'&&!failure){
        const visual=await page.evaluate(()=>globalThis.__visual);stateReport.debug=visual;
        const allowedRadius=new Set([4,6,8,10,12,999]);
        const allowedIconSizes=new Set(['13x13','14x14','15x15','16x16','20x20','24x24']);
        if(!visual||visual.length!==3)stateReport.issues.push({type:'visual',severity:'hard',detail:'visual probe did not visit all pages'});
        else{
          const h1Sizes=[...new Set(visual.map(view=>view.h1?.size))];
          if(h1Sizes.length>1||h1Sizes[0]===undefined)stateReport.issues.push({type:'visual',severity:'hard',detail:'page h1 sizes differ: '+JSON.stringify(visual.map(view=>view.h1?.size))});
          const chipHeights=[...new Set(visual.flatMap(view=>view.chips))];
          if(chipHeights.length>1)stateReport.issues.push({type:'visual',severity:'hard',detail:'chip heights differ: '+JSON.stringify(chipHeights)});
          for(const view of visual){
            const badRadius=view.radii.filter(entry=>!allowedRadius.has(entry.value)).map(entry=>entry.value+' '+entry.tag+'.'+entry.className);
            if(badRadius.length)stateReport.issues.push({type:'visual',severity:'hard',detail:view.view+' radii off scale: '+[...new Set(badRadius)].slice(0,4).join(', ')});
            const badIcon=view.icons.filter(icon=>icon.stroke!=='1.6px'||icon.fill!=='none'||!allowedIconSizes.has(icon.width+'x'+icon.height));
            if(badIcon.length)stateReport.issues.push({type:'visual',severity:'hard',detail:view.view+' icons off token: '+JSON.stringify(badIcon.slice(0,3))});
          }
        }
      }
      // The reader body is a labelled, keyboard-scrollable region (opening at the bottom, so test PageUp then PageDown).
      if(state.name==='library-reader-scroll-region'&&!failure){
        const region=await page.evaluate(()=>({
          role:document.querySelector('#history')?.getAttribute('role')||'',
          label:(document.querySelector('#history')?.getAttribute('aria-label')||'').trim(),
          tabindex:document.querySelector('#history')?.getAttribute('tabindex')||'',
          scrollTop:document.querySelector('#history')?.scrollTop||0,
          outline:(()=>{const node=document.querySelector('#history');if(!node)return '';node.focus({preventScroll:true});const style=getComputedStyle(node);return style.outlineStyle+' '+style.outlineWidth;})()
        }));
        if(region.role!=='region'||!region.label)stateReport.issues.push({type:'scroll-region',severity:'hard',detail:'history region lacks role/label'});
        if(region.tabindex!=='0')stateReport.issues.push({type:'scroll-region',severity:'hard',detail:'history region is not keyboard focusable'});
        if(region.outline.startsWith('none'))stateReport.issues.push({type:'scroll-region',severity:'hard',detail:'focused history region shows no focus ring'});
        await page.keyboard.press('PageUp');await page.waitForTimeout(250);
        const up=await page.evaluate(()=>({top:document.querySelector('#history')?.scrollTop||0,active:document.activeElement?.id||''}));
        await page.keyboard.press('PageDown');await page.waitForTimeout(250);
        const down=await page.evaluate(()=>({top:document.querySelector('#history')?.scrollTop||0,active:document.activeElement?.id||''}));
        if(up.active!=='history'||up.top>=region.scrollTop)stateReport.issues.push({type:'scroll-region',severity:'hard',detail:'PageUp did not scroll the focused history region (top '+up.top+' vs '+region.scrollTop+')'});
        if(down.active!=='history'||down.top<=up.top)stateReport.issues.push({type:'scroll-region',severity:'hard',detail:'PageDown did not scroll back down in history region (top '+down.top+' vs '+up.top+')'});
      }
      // Very short searches explain the minimum length instead of running a chat search.
      if(state.name==='library-search-too-short'&&!failure){
        const short=await page.evaluate(()=>({hint:(document.querySelector('.catalog-hint')?.textContent||'').trim(),hits:document.querySelectorAll('.search-result').length}));
        if(!/至少 3 个字/.test(short.hint))stateReport.issues.push({type:'search',severity:'hard',detail:'short query hint is "'+short.hint+'"'});
        if(short.hits)stateReport.issues.push({type:'search',severity:'hard',detail:'short query produced chat hits'});
      }
      // Typing again inside the debounce window must apply only the final query.
      if(state.name==='library-search-rapid'&&!failure){
        const rapid=await page.evaluate(()=>({value:document.querySelector('#session-search')?.value||'',hits:document.querySelectorAll('.search-result').length,hint:document.querySelector('#catalog .catalog-hint')?.textContent||''}));
        if(rapid.value!=='登录流程')stateReport.issues.push({type:'search',severity:'hard',detail:'final query is "'+rapid.value+'"'});
        if(!rapid.hits)stateReport.issues.push({type:'search',severity:'hard',detail:'final query produced no hits'});
        if(/至少 3 个字/.test(rapid.hint))stateReport.issues.push({type:'search',severity:'hard',detail:'stale short-query hint survived'});
      }
      // Repeated copy clicks stay consistent and keep announcing.
      if(state.name==='library-copy-rapid'&&!failure){
        const rapid=await page.evaluate(()=>({toast:(document.querySelector('#toast')?.textContent||'').trim(),hidden:Boolean(document.querySelector('#toast')?.hidden),announcer:(document.querySelector('#live-announcer')?.textContent||'').trim()}));
        if(rapid.hidden||!/已复制/.test(rapid.toast))stateReport.issues.push({type:'copy',severity:'hard',detail:'rapid copy lost its toast'});
        if(!/已复制/.test(rapid.announcer))stateReport.issues.push({type:'copy',severity:'hard',detail:'rapid copy lost its announcement'});
      }
      // A failed search keeps the dialog and query, announces the error and recovers on retry.
      if(state.name==='library-search-dialog-error'&&!failure){
        const search=await page.evaluate(()=>globalThis.__searchError);
        if(!search?.failed?.open)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'search failure closed the dialog'});
        else{
          if(!search.failed.error||search.failed.role!=='alert')stateReport.issues.push({type:'reader-search',severity:'hard',detail:'search failure has no alert: '+JSON.stringify(search.failed)});
          else if(!/搜索暂时不可用/.test(search.failed.error))stateReport.issues.push({type:'reader-search',severity:'hard',detail:'search failure message is "'+search.failed.error+'"'});
          if(search.failed.value!=='登录流程')stateReport.issues.push({type:'reader-search',severity:'hard',detail:'failed search lost the query'});
          if(!search.failed.focused)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'focus did not move to the search error'});
          if(search.failed.hits)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'failed search still listed hits'});
          if(!search.recovered.hits||search.recovered.error)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'retrying did not restore results: '+JSON.stringify(search.recovered)});
        }
      }
      // Search with no matches explains itself and leaves the form usable.
      if(state.name==='library-search-dialog-empty'&&!failure){
        const empty=await page.evaluate(()=>{const dialog=document.querySelector('#dialog');return {open:Boolean(dialog?.open),hits:document.querySelectorAll('#dialog-body .search-hit').length,count:(dialog?.querySelector('#dialog-body .hint')?.textContent||'').trim(),explain:(dialog?.querySelector('#dialog-body .search-hits .subtitle')?.textContent||'').trim(),input:Boolean(dialog?.querySelector('input[name="history-search"]'))};});
        if(!empty.open||empty.hits)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'empty search still lists hits or closed the dialog'});
        if(empty.count)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'empty search shows a count: "'+empty.count+'"'});
        if(!empty.explain)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'empty search has no explanation'});
        if(!empty.input)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'search form disappeared after an empty result'});
      }
      // Context view keeps the matched record readable, returns to the same results and closes.
      if(state.name==='library-search-context'&&!failure){
        const ctx=await page.evaluate(()=>globalThis.__context);
        if(!ctx||!ctx.view.open)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'context dialog did not open'});
        else{
          if(ctx.view.title!=='命中上下文')stateReport.issues.push({type:'reader-search',severity:'hard',detail:'context title is "'+ctx.view.title+'"'});
          if(!ctx.view.hasMessage)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'context view shows no message'});
          if(ctx.view.barPosition!=='sticky'||!ctx.view.back)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'back-to-results bar is not sticky'});
          if(ctx.returned.title!=='搜索这段会话')stateReport.issues.push({type:'reader-search',severity:'hard',detail:'returning shows "'+ctx.returned.title+'"'});
          if(ctx.returned.value!=='登录流程')stateReport.issues.push({type:'reader-search',severity:'hard',detail:'search text was lost: "'+ctx.returned.value+'"'});
          if(ctx.returned.hits<1)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'returning lost the hit list'});
          if(!ctx.closed)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'Escape did not close the search dialog'});
        }
      }
      // A catalog hit opens the original excerpt in a dialog and closes with Escape.
      if(state.name==='library-search-hit-dialog'&&!failure){
        const hit=await page.evaluate(()=>globalThis.__hitDialog);
        if(!hit?.opened?.open||!hit.opened.hasMessage)stateReport.issues.push({type:'search-hit',severity:'hard',detail:'catalog hit did not open its original excerpt'});
        else if(!hit.opened.title||hit.opened.title==='搜索这段会话')stateReport.issues.push({type:'search-hit',severity:'hard',detail:'excerpt dialog title is "'+hit.opened.title+'"'});
        if(!hit?.closed)stateReport.issues.push({type:'search-hit',severity:'hard',detail:'Escape did not close the excerpt dialog'});
      }
      // The in-reader search dialog must return original-message hits.
      if(state.name==='library-search-dialog'&&!failure){
        const search=await page.evaluate(()=>({open:Boolean(document.querySelector('#dialog')?.open),title:(document.querySelector('#dialog-title')?.textContent||'').trim(),hits:document.querySelectorAll('#dialog-body .search-hit').length,focusInside:Boolean(document.querySelector('#dialog')?.contains(document.activeElement))}));
        if(!search.open)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'search dialog did not open'});
        if(!search.hits)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'search dialog returned no hits'});
        if(!search.focusInside)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'focus is outside the search dialog'});
        const snippets=await page.evaluate(()=>[...document.querySelectorAll('#dialog-body .search-hit p')].map(element=>(element.textContent||'').trim()));
        const raw=snippets.find(text=>/\||\*\*|```|^\s*#/.test(text));
        if(raw)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'snippet still shows raw markdown: '+raw.slice(0,60)});
        if(!snippets.length)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'search hits have no snippet text'});
        const marks=await page.evaluate(()=>document.querySelectorAll('#dialog-body .search-hit mark').length);
        if(!marks)stateReport.issues.push({type:'reader-search',severity:'hard',detail:'search hits have no highlighted match'});
      }
      // The handoff action must report success and leave the prompt on the clipboard.
      if(state.name==='library-handoff'&&!failure){
        const handoff=await page.evaluate(async()=>{const feedback=document.querySelector('.continuation-feedback');let clipboard='';try{clipboard=await navigator.clipboard.readText();}catch{}return {state:feedback?.dataset.state||'',message:(feedback?.textContent||'').trim(),clipboard};});
        if(handoff.state!=='success')stateReport.issues.push({type:'handoff',severity:'hard',detail:'handoff did not report success: '+(handoff.message||'(no feedback)')});
        if(browserName==='chromium'&&handoff.clipboard.length<50)stateReport.issues.push({type:'handoff',severity:'hard',detail:'handoff clipboard holds '+handoff.clipboard.length+' characters'});
      }
      // Scrolling up shows "back to latest"; activating it returns to the end and hides it.
      if(state.name==='library-reader-scroll'&&!failure){
        const scroll=await page.evaluate(()=>globalThis.__scroll);stateReport.debug=scroll;
        if(!scroll?.before||scroll.before.gap>20)stateReport.issues.push({type:'reader-scroll',severity:'hard',detail:'reader did not open at the end (gap '+(scroll?.before?.gap??'?')+')'});
        if(!scroll?.before?.initialHidden)stateReport.issues.push({type:'reader-scroll',severity:'hard',detail:'back-to-latest was visible on initial bottom open'});
        if(!scroll?.visible)stateReport.issues.push({type:'reader-scroll',severity:'hard',detail:'back-to-latest did not appear after scrolling up'});
        if(!scroll?.nearBottom)stateReport.issues.push({type:'reader-scroll',severity:'hard',detail:'back-to-latest did not return to the end'});
        if(!scroll?.hidden)stateReport.issues.push({type:'reader-scroll',severity:'hard',detail:'back-to-latest stayed visible at the end'});
      }
      // The copied status clears itself so the header does not keep stale text.
      if(state.name==='library-code-copy-timeout'&&!failure){
        const status=await page.evaluate(()=>{const element=document.querySelector('.md-copy-status');return {text:(element?.textContent||'').trim(),state:element?.dataset.state};});
        if(status.text||status.state)stateReport.issues.push({type:'copy',severity:'hard',detail:'copy status did not clear ('+status.text+'/'+status.state+')'});
      }
      // Code copy must confirm and put the exact code on the clipboard.
      if(state.name==='library-copy-code'&&!failure){
        const code=await page.evaluate(async()=>{let clipboard='';try{clipboard=await navigator.clipboard.readText();}catch{}const element=document.querySelector('.md-copy-status');return {status:(element?.textContent||'').trim(),state:element?.dataset.state,clipboard};});
        if(code.status!=='已复制')stateReport.issues.push({type:'copy',severity:'hard',detail:'code copy status is "'+code.status+'"'});
        if(code.state!=='success')stateReport.issues.push({type:'copy',severity:'hard',detail:'code copy status state is "'+code.state+'"'});
        if(browserName==='chromium'&&!code.clipboard.includes('const safe'))stateReport.issues.push({type:'copy',severity:'hard',detail:'clipboard does not hold the code block'});
      }
      // A long body must offer a continue control and finish loading after one click.
      if(state.name==='library-lazy-body'&&!failure){
        const lazy=await page.evaluate(()=>globalThis.__lazy);stateReport.debug=lazy;
        if(!lazy||!lazy.before)stateReport.issues.push({type:'lazy-body',severity:'hard',detail:'long body offered no continue control ('+JSON.stringify(lazy)+')'});
        else if(lazy.after)stateReport.issues.push({type:'lazy-body',severity:'hard',detail:'continue control still present after loading the rest'});
        else if(lazy.focus?.tag==='body'||!lazy.focus?.tag)stateReport.issues.push({type:'lazy-body',severity:'hard',detail:'focus fell to body after loading the full body'});
        else if(lazy.focus.tag!=='article')stateReport.issues.push({type:'lazy-body',severity:'hard',detail:'focus landed on '+lazy.focus.tag+' instead of the message'});
      }
      // The source-check action must report a result and restore the button.
      if(state.name==='settings-check-busy'&&!failure){
        const check=await page.evaluate(()=>globalThis.__checkBusy);
        if(check?.busy?.busy!=='true'||!check.busy.disabled)stateReport.issues.push({type:'action-feedback',severity:'hard',detail:'check button did not show a busy state: '+JSON.stringify(check?.busy)});
        else if(!/正在请求检查/.test(check.busy.label||''))stateReport.issues.push({type:'action-feedback',severity:'hard',detail:'busy label is "'+check.busy.label+'"'});
        else if(check.busy.feedback&&!/已提交检查任务/.test(check.busy.feedback))stateReport.issues.push({type:'action-feedback',severity:'hard',detail:'unexpected feedback during the check: '+check.busy.feedback});
        if(check?.done?.busy==='true'||!check?.done?.enabled)stateReport.issues.push({type:'action-feedback',severity:'hard',detail:'check button never returned to idle: '+JSON.stringify(check?.done)});
        if(check?.done?.label!=='立即检查所有来源')stateReport.issues.push({type:'action-feedback',severity:'hard',detail:'idle label is "'+check?.done?.label+'"'});
        if(!check?.done?.feedback)stateReport.issues.push({type:'action-feedback',severity:'hard',detail:'check produced no completion feedback'});
      }
      if(state.name==='settings-check-action'&&!failure){
        const action=await page.evaluate(()=>{
          const feedback=document.querySelector('.settings-feedback');
          const control=[...document.querySelectorAll('.settings-actions .button')].find(element=>/立即检查所有来源/.test(element.textContent||''));
          return {message:(feedback?.textContent||'').trim(),disabled:Boolean(control?.disabled),busy:control?.getAttribute('aria-busy'),focused:document.activeElement===control};
        });
        stateReport.debug={...action,active:await page.evaluate(()=>({tag:document.activeElement?.tagName.toLowerCase()||'',id:document.activeElement?.id||'',class:String(document.activeElement?.className||'').slice(0,40)})),href:await page.evaluate(()=>location.href)};
        if(!action.message)stateReport.issues.push({type:'action-feedback',severity:'hard',detail:'check action produced no status message'});
        if(action.disabled||action.busy==='true')stateReport.issues.push({type:'action-feedback',severity:'hard',detail:'check action did not restore the button'});
        if(!action.focused)stateReport.issues.push({type:'action-feedback',severity:'hard',detail:'check action dropped keyboard focus'});
      }
      // dialog focus contract
      if(state.name==='settings-help'&&!failure){
        const dialog=await page.evaluate(()=>{const node=document.querySelector('#dialog');return node?.open?{open:true,focusInside:node.contains(document.activeElement),labelledBy:node.getAttribute('aria-labelledby'),modal:node.getAttribute('aria-modal')}:{open:false};});
        if(!dialog.open)stateReport.issues.push({type:'dialog',severity:'hard',detail:'help dialog did not open (view: '+result.meta.h1+')'});
        else{
          if(!dialog.focusInside)stateReport.issues.push({type:'dialog',severity:'hard',detail:'focus not inside dialog'});
          if(dialog.modal!=='true')stateReport.issues.push({type:'dialog',severity:'hard',detail:'aria-modal not true'});
        }
      }
      {
        const structural=await page.evaluate(()=>{
          const ids={};for(const element of document.querySelectorAll('[id]'))ids[element.id]=(ids[element.id]||0)+1;
          const duplicates=Object.entries(ids).filter(([,count])=>count>1).map(([id,count])=>id+'×'+count).slice(0,4);
          const missing=[];for(const element of document.querySelectorAll('[aria-labelledby],[aria-describedby]')){
            for(const attr of ['aria-labelledby','aria-describedby']){
              const value=element.getAttribute(attr);if(!value)continue;
              for(const id of value.split(/\s+/))if(!document.getElementById(id))missing.push(attr+'='+id);
            }
          }
          const noAlt=[...document.querySelectorAll('img')].filter(image=>!image.hasAttribute('alt')).map(image=>image.getAttribute('src')||'').slice(0,3);
          return {duplicates,missing:[...new Set(missing)].slice(0,4),noAlt};
        });
        if(structural.duplicates.length)stateReport.issues.push({type:'semantics',severity:'hard',detail:'duplicate ids: '+structural.duplicates.join(', ')});
        if(structural.missing.length)stateReport.issues.push({type:'semantics',severity:'hard',detail:'missing aria references: '+structural.missing.join(', ')});
        if(structural.noAlt.length)stateReport.issues.push({type:'semantics',severity:'hard',detail:'images without alt: '+structural.noAlt.join(', ')});
      }
      for(const issue of stateReport.issues){if(issue.severity==='hard')report.hard++;else report.warn++;}
      report.states.push(stateReport);
      if(!noShot)await page.screenshot({path:join(auditDir,state.name+'-'+width+'.png'),...(browserName==='chromium'?{}:{caret:'initial'})});
      // Close dialogs after the screenshot so the shot shows the open state.
      if(state.name==='settings-help'&&!failure){await page.keyboard.press('Escape');await page.waitForTimeout(250);}
      if(state.name==='library-search-dialog'&&!failure){await page.keyboard.press('Escape');await page.waitForTimeout(250);}
      if(state.name==='settings-help-copy'&&!failure){await page.keyboard.press('Escape');await page.waitForTimeout(250);}
      if(state.name==='settings-help-content'&&!failure){await page.keyboard.press('Escape');await page.waitForTimeout(250);}
      if((state.name==='library-search-context-view'||state.name==='library-search-hit-view')&&!failure){await page.keyboard.press('Escape');await page.waitForTimeout(250);}
      if(state.name==='access-required-screen'&&!failure){await page.goto(currentOrigin+'/#'+currentAccess);await page.waitForTimeout(1100);}
      if(state.name==='library-handoff-fallback'&&!failure){await page.evaluate(()=>{const clipboard=navigator.clipboard;if(clipboard.__originalWriteText)clipboard.writeText=clipboard.__originalWriteText;delete clipboard.__originalWriteText;}).catch(()=>{});}
      if(state.name==='library-tool-logs-persist'&&!failure){await page.evaluate(()=>localStorage.removeItem('sessora-show-tools')).catch(()=>{});}
      if(state.name.startsWith('media-')&&!failure){await page.emulateMedia({forcedColors:null,reducedMotion:null});}
      if(pageErrors.length+consoleErrors.length>before)report.console.push({state:state.name,width,messages:pageErrors.slice(before).concat(consoleErrors.slice(before))});
    }
    await context.close();
  }
  report.pageErrors=pageErrors;report.consoleErrors=consoleErrors;
  writeFileSync(join(auditDir,'report.json'),JSON.stringify(report,null,2)+'\n');
  const failures=report.states.flatMap(state=>state.issues.filter(issue=>issue.severity==='hard').map(issue=>({state:state.name,width:state.width,...issue})));
  if(jsonOnly)console.log(JSON.stringify({hard:report.hard,warn:report.warn,failures,consoleErrors:consoleErrors.length},null,2));
  else{
    console.log('UI audit — '+new Date().toISOString());
    console.log('states: '+report.states.length+', hard: '+report.hard+', warn: '+report.warn+', console errors: '+consoleErrors.length);
    for(const failure of failures)console.log('  ✗ ['+failure.state+' @'+failure.width+'] '+failure.type+': '+failure.detail);
    const warnings=report.states.flatMap(state=>state.issues.filter(issue=>issue.severity==='warn').map(issue=>({state:state.name,width:state.width,...issue})));
    for(const warning of warnings.slice(0,30))console.log('  ⚠ ['+warning.state+' @'+warning.width+'] '+warning.type+': '+warning.detail);
    if(warnings.length>30)console.log('  … '+(warnings.length-30)+' more warnings');
    console.log('report: .impeccable/audit/report.json');
  }
  process.exitCode=report.hard?1:0;
}finally{
  await browser.close();await close();rmSync(root,{recursive:true,force:true});rmSync(temporary,{recursive:true,force:true});
}
