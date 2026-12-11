// Independent acceptance for the reworked two-page product (project sharing + session library).
// Everything runs against an isolated fixture home/user; failures are injected in the browser
// only. It never touches the real daemon, ~/.sessora or the user's client configuration.
import {chromium,expect} from '@playwright/test';
import {mkdtempSync,mkdirSync,writeFileSync,readFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {strict as assert} from 'node:assert';
import {startFixture} from './ui-fixture.ts';
import {apply as applyDsh} from '../integrations/dsh.mjs';

expect.configure({timeout:12_000});

const review=join(import.meta.dirname,'../.impeccable/review');
mkdirSync(review,{recursive:true});
// Projects live under .impeccable/review (git-excluded) because a fixture in /tmp is
// intentionally folded by the product; the fold itself is covered by a dedicated case below.
const fixtureRoot=mkdtempSync(join(review,'.fixture-ui-'));
const home=join(fixtureRoot,'center'),user=join(fixtureRoot,'user');
mkdirSync(home);mkdirSync(user);
const exampleDir=join(fixtureRoot,'示例项目'),secondDir=join(fixtureRoot,'第二个项目');
for(const dir of [exampleDir,secondDir])mkdirSync(dir);
// One /tmp project exercises the "临时目录项目" fold.
const temporaryDir=mkdtempSync(join(tmpdir(),'sessora-ui-temporary-project-'));
writeFileSync(join(home,'config.json'),JSON.stringify({version:1,poll_ms:60000,sources:[]}));
mkdirSync(join(user,'.dsh/profiles/desktop'),{recursive:true});
writeFileSync(join(user,'.dsh/profiles/desktop/cordis.patch.yml'),'- id: preserved\n  name: existing-model\n');

const {store,client,close}=await startFixture(home,user);
const browser=await chromium.launch();
const context=await browser.newContext({viewport:{width:1440,height:1000}});
const page=await context.newPage();
const pageErrors=[],consoleErrors=[],external=[],rpcCalls=[],writes=[],launches=[],screenshots=[];
const fail={zcode:true,status:false,overview:false,open:false,agent:false};
page.on('pageerror',error=>pageErrors.push(error.message));
page.on('console',message=>{
  if(message.type()!=='error')return;
  // Chromium logs injected 400/503 RPC responses as console errors; those are expected.
  if(message.text().includes('Failed to load resource')&&(message.location()?.url||'').includes('/api/rpc'))return;
  consoleErrors.push(message.text()+' @ '+(message.location()?.url||''));
});
page.on('request',request=>{
  const url=request.url();if(!/^https?:/.test(url))return;
  if(new URL(url).hostname!=='127.0.0.1')external.push(url);
});
try{
  const steps=[];
  const log=name=>{steps.push(name);console.log('✓ '+name);};
  async function shot(name){
    const file=name+'.png';
    // Capture switches after their short state transition has finished.
    await page.locator('.agent-switch-track > span').evaluateAll(async elements=>{await Promise.all(elements.flatMap(element=>element.getAnimations().map(animation=>animation.finished.catch(()=>{}))));});
    await page.screenshot({path:join(review,file),fullPage:true});
    screenshots.push(file);
  }
  async function noOverflow(label){
    const bounds=await page.evaluate(()=>({doc:document.documentElement.scrollWidth,body:document.body.scrollWidth,inner:innerWidth,main:document.querySelector('main')?.getBoundingClientRect().right||0}));
    if(bounds.doc>bounds.inner+1||bounds.body>bounds.inner+1||bounds.main>bounds.inner+1)throw new Error(label+' horizontal overflow: '+JSON.stringify(bounds));
  }
  async function projectBeforeAgent(project,agent,label){
    const [left,right]=await Promise.all([project.boundingBox(),agent.boundingBox()]);
    assert.ok(left&&right&&left.x+left.width<=right.x+1&&
      Math.abs(left.y+left.height/2-(right.y+right.height/2))<=1,label);
  }
  const projectName=async()=>page.locator('.sharing-detail-name').textContent();
  const connectParams=kind=>writes.filter(write=>(write.harness||'dsh')===kind);
  const clientRow=kind=>page.locator('.sharing-client[data-client="'+kind+'"]');

  // ---------- fixture data: two normal projects, one temporary project ----------
  const events=[
    {key:'q',part:'text',order:0,kind:'message.user',text:'继续完善项目登录流程。'},
    {key:'a',part:'text',order:1,kind:'message.assistant',text:'# 登录方案\n\n已经完成接口设计，接着验证。\n\n```js\nconst safe = "<img src=x onerror=alert(1)>";\n```\n\n| 检查 | 状态 |\n| --- | --- |\n| 项目隔离 | 通过 |'}
  ];
  const stamp=offset=>new Date(Date.now()-offset*60_000).toISOString();
  let count=0;
  async function ingest(kind,uid,native,cwd,title,offset,body=events){
    await store.call('source.upsert',{id:kind,harness:kind,root_path:fixtureRoot});
    await store.call('ingest.begin',{run:'run-'+(++count),replace:true,session:{id:uid,source_id:kind,native_id:native,cwd,title,updated_at:stamp(offset)}});
    await store.call('ingest.stage',{run:'run-'+count,events:body});
    await store.call('ingest.finish',{run:'run-'+count,source_id:kind,stream:uid,cursor:{offset:body.length}});
  }
  for(const kind of ['codex','dsh','zcode','claude']){
    await ingest(kind,kind+':0',kind+'-0',exampleDir,kind+' · 项目讨论',0);
    await ingest(kind,kind+':1',kind+'-1',secondDir,kind+' · 项目讨论',2);
  }
  await ingest('codex','codex:temp','codex-temp',temporaryDir,'临时记录',4);
  await ingest('dsh','dsh:temp','dsh-temp',temporaryDir,'临时记录',4);

  // ---------- browser-level failure injection ----------
  await page.route('**/api/rpc',async route=>{
    let data;try{data=route.request().postDataJSON();}catch{return route.continue();}
    rpcCalls.push(data.method);
    if(data.method==='agents.settings.set'&&fail.agent){fail.agent=false;await route.fulfill({status:503,contentType:'application/json',body:JSON.stringify({error:'UNAVAILABLE',message:'设置暂时无法保存，请重试。'})});return;}
    if(data.method==='app.update.check'&&data.params?.force){await route.fulfill({status:200,contentType:'application/json',body:JSON.stringify({result:{status:'update_available',current_version:'0.0.1',latest_version:'0.2.0',has_update:true,release_url:'https://github.com/shy3130/sessora/releases/tag/v0.2.0',releases_url:'https://github.com/shy3130/sessora/releases',published_at:'2026-12-12T08:00:00Z',checked_at:'2026-12-12T08:05:00Z'}})});return;}
    if(data.method==='integration.status'&&fail.status){await route.fulfill({status:503,contentType:'application/json',body:JSON.stringify({error:'UNAVAILABLE',message:'状态暂时无法读取，请重试。'})});return;}
    if(data.method==='integration.overview'&&fail.overview){await route.fulfill({status:503,contentType:'application/json',body:JSON.stringify({error:'UNAVAILABLE',message:'共享状态列表暂时无法读取，请重试。'})});return;}
    if(data.method==='integration.open'){
      launches.push({harness:data.params.harness,clipboard:await page.evaluate(()=>navigator.clipboard.readText())});
      await route.fulfill({
        status:fail.open?404:200,contentType:'application/json',
        body:JSON.stringify(fail.open?{error:'APP_NOT_FOUND',message:'找不到桌面应用。'}:{result:{}})
      });
      return;
    }
    if(data.method==='integration.connect'){
      writes.push(data.params);
      if(data.params.harness==='zcode'&&fail.zcode){fail.zcode=false;await route.fulfill({status:400,contentType:'application/json',body:JSON.stringify({error:'TEST_FAILURE',message:'ZCode 配置暂时无法保存。'})});return;}
    }
    await route.continue();
  });

  const ui=await client.call('ui.start',{port:0});
  await context.grantPermissions(['clipboard-read','clipboard-write'],{origin:ui.origin});

  // ---------- 1. unauthorized page; authorized shell; default integration page ----------
  await page.goto(ui.origin);
  await expect(page.getByRole('heading',{name:'此浏览器尚未连接 Sessora',exact:true})).toBeVisible();
  await expect(page.locator('#connection')).toHaveAttribute('data-state','unauthorized');
  assert.equal(await page.locator('.sharing-page').count(),0,'unauthorized page must not mount the sharing page');
  log('未授权页出现，未挂载任何页面');

  await page.goto(ui.url);
  await expect(page.locator('.main-navigation .nav-item')).toHaveCount(2);
  await expect(page.locator('.main-navigation .nav-item')).toHaveText(['对话与续聊','连接 AI 工具']);
  await expect(page.locator('.main-navigation a[data-view="library"]')).toHaveAttribute('aria-current','page');
  await expect(page.locator('#page-title')).toHaveText('对话与续聊');
  await expect(page.locator('#connection')).toHaveAttribute('data-state','connected');
  await expect(page.locator('#ready-clients')).toBeVisible();
  await expect(page.locator('.library')).toBeVisible();
  await page.locator('.main-navigation a[data-view="integration"]').click();
  await expect(page.locator('.sharing-page')).toBeVisible();
  await expect(page.locator('.sharing-list .sharing-project')).toHaveCount(2);
  for(const index of [0,1])await expect(page.locator('.sharing-list .sharing-project').nth(index)).toBeVisible();
  await expect(page.locator('.sharing-detail-name')).toHaveText('示例项目');
  await expect(page.locator('.sharing-primary')).toHaveText('一键连上常用工具');
  await expect(page.locator('.sharing-detail-head .chip')).toHaveText('待连接');
  await expect(page.locator('.sharing-list .sharing-project .chip')).toHaveText(['待连接','待连接']);
  log('授权后默认首页=对话与续聊，导航两项，切到连接 AI 工具后两个项目行可见');
  await shot('integration-unshared-1440');

  // ---------- 2. unshared chips; switching projects writes nothing ----------
  const exampleRow=page.locator('.sharing-list .sharing-project').filter({hasText:'示例项目'});
  const secondRow=page.locator('.sharing-list .sharing-project').filter({hasText:'第二个项目'});
  const chipOf=row=>row.locator('.chip');
  await expect(chipOf(exampleRow)).toHaveText('待连接');
  await expect(chipOf(secondRow)).toHaveText('待连接');
  assert.equal(await exampleRow.locator('.chip').count(),1,'one sharing chip per project row');
  await secondRow.click();
  await expect(secondRow).toHaveAttribute('aria-pressed','true');
  await expect(page.locator('.sharing-detail-name')).toHaveText('第二个项目');
  await expect(page.locator('.sharing-primary')).toHaveText('一键连上常用工具');
  assert.equal(writes.length,0,'switching projects must not write configuration');
  await exampleRow.click();
  await expect(exampleRow).toHaveAttribute('aria-pressed','true');
  await expect(page.locator('.sharing-detail-name')).toHaveText('示例项目');
  assert.equal(writes.length,0,'switching back must not write configuration');
  log('待连接 chip 可见；切换项目不产生 integration.connect');

  // ---------- 7a. temporary project fold ----------
  await expect(page.locator('.sharing-fold')).toContainText('临时与草稿目录（1）');
  assert.equal(await page.locator('.sharing-fold').evaluate(element=>element.open),false,'temporary projects start collapsed');
  await expect(page.locator('.sharing-fold .sharing-project')).toBeHidden();
  await page.locator('.sharing-fold > summary').click();
  await expect(page.locator('.sharing-fold .sharing-project')).toBeVisible();
  await page.locator('.sharing-fold > summary').click();
  await expect(page.locator('.sharing-fold .sharing-project')).toBeHidden();
  log('临时与草稿目录默认折叠，可展开');

  // ---------- 3. one-click sharing with a partial failure, then retry ----------
  await page.locator('.sharing-primary').click();
  await expect(page.locator('.sharing-primary')).toHaveText('重试未完成的连接',{timeout:30_000});
  assert.equal(connectParams('codex').length,1);
  assert.equal(connectParams('dsh').length,1);
  assert.equal(connectParams('zcode').length,1);
  assert.equal(connectParams('claude').length,1);
  await expect(page.locator('.sharing-receipt')).toContainText('有工具连接未完成');
  await page.locator('.sharing-primary').click();
  await expect(page.locator('.sharing-primary')).toHaveText('去看看对话记录',{timeout:30_000});
  assert.equal(connectParams('codex').length,1);
  assert.equal(connectParams('dsh').length,1);
  assert.equal(connectParams('zcode').length,2);
  assert.equal(connectParams('claude').length,1);
  const projectIds=[...new Set(writes.map(write=>write.project_id))];
  assert.equal(writes.length,5,'codex/dsh/zcode/claude plus one zcode retry');
  assert.equal(projectIds.length,1,'every write targets the selected project');
  const exampleProject=await client.call('project.resolve',{cwd:exampleDir});
  assert.equal(projectIds[0],exampleProject.id,'writes target the current project only');
  const dshConfig=readFileSync(join(user,'.dsh/profiles/desktop/cordis.patch.yml'),'utf8');
  assert.ok(dshConfig.includes('existing-model'),'DSH setup preserved existing user settings');
  assert.ok(dshConfig.includes('sessora-live'),'DSH setup wrote the managed block');
  await expect(page.locator('.sharing-copy')).toBeVisible();
  await expect(page.locator('.sharing-receipt')).toHaveAttribute('aria-live','polite');
  await expect(page.locator('.sharing-receipt')).toContainText('已连接 4 个工具');
  await expect(page.locator('#sharing-clients-list > .sharing-client')).toHaveCount(5);
  await expect(clientRow('antigravity')).toBeVisible();
  for(const kind of ['codex','dsh','zcode','claude']){
    await expect(clientRow(kind)).toHaveAttribute('data-state','saved');
    await expect(clientRow(kind).locator('.sharing-client-word')).toHaveText('已配置 · 等你使用');
  }
  await expect(chipOf(exampleRow)).toHaveText('已连 4 个');
  await expect(chipOf(secondRow)).toHaveText('待连接');
  await expect(page.locator('.sharing-detail-head .chip')).toHaveText('已连 4 个');
  log('一键连接部分失败→重试成功；写入次数/项目隔离/DSH 保留/五卡片状态词正确');

  // check collapsed advanced panel: SESSORA_OFF isolation copy, live windows, and preview
  await page.locator('.sharing-advanced > summary').click();
  await expect(page.locator('.sharing-live-body')).toBeVisible();
  await page.locator('.sharing-iso-copy').click();
  await expect(page.locator('#toast')).toContainText('已复制隔离启动命令');
  await expect(page.locator('.sharing-preview-body')).toBeVisible();

  // sharing state is project-scoped: the other project stays unshared
  await secondRow.click();
  await expect(page.locator('.sharing-primary')).toHaveText('一键连上常用工具');
  await expect(page.locator('.sharing-detail-head .chip')).toHaveText('待连接');
  assert.equal(writes.length,5,'viewing an unshared project must not write configuration');
  await exampleRow.click();
  await expect(page.locator('.sharing-primary')).toHaveText('去看看对话记录');
  log('共享状态按项目隔离');

  // ---------- 8. status/overview failure shows 状态未知 and recovers ----------
  fail.status=true;fail.overview=true;
  await page.locator('.sharing-recheck').click();
  await expect(page.locator('.sharing-detail-head .chip')).toHaveText('状态未知',{timeout:15_000});
  await expect(page.locator('.sharing-receipt')).toContainText('状态暂时无法读取');
  await expect(chipOf(exampleRow)).toHaveText('待检查');
  await expect(page.locator('.sharing-primary')).toHaveText('重新检查');
  await page.screenshot({path:join(review,'integration-status-error-1440.png'),fullPage:true});
  screenshots.push('integration-status-error-1440.png');
  fail.status=false;fail.overview=false;
  await page.locator('.sharing-recheck').click();
  await expect(page.locator('.sharing-detail-head .chip')).toHaveText('已连 4 个',{timeout:15_000});
  await expect(chipOf(exampleRow)).toHaveText('已连 4 个');
  await expect(page.locator('.sharing-primary')).toHaveText('去看看对话记录');
  await expect(clientRow('zcode').locator('.sharing-client-word')).toHaveText('已配置 · 等你使用');
  log('integration.status/overview 失败→状态未知；重新检查恢复');

  // ---------- 4. 去看看对话记录 -> filtered library, real links, reader, copy ----------
  const projectKey=await exampleRow.getAttribute('data-project');
  assert.ok(projectKey&&projectKey.startsWith('project:'),'project row exposes its group key');
  await page.locator('.sharing-primary').click();
  await expect(page.locator('#page-title')).toHaveText('对话与续聊');
  await expect(page.locator('#home-project')).toHaveValue(projectKey);
  await expect(page.locator('.session-item')).toHaveCount(4);
  await expect(page.locator('.session-item .session-open')).toHaveCount(4);
  const links=page.locator('.session-item .session-open');
  for(let index=0;index<4;index++){
    const link=links.nth(index);
    assert.equal(await link.evaluate(element=>element.tagName),'A','session rows are real links');
    const href=await link.getAttribute('href');
    assert.ok(href&&href.includes('view=library')&&href.includes('uid='),'session link carries a uid deep link');
  }
  await expect(page.locator('.session-item .session-copy')).toHaveCount(4);
  await expect(page.locator('.session-item .session-copy').first()).toBeVisible();
  await links.first().click();
  await expect(page.locator('#detail .reader-head')).toBeVisible({timeout:20_000});
  await expect(page.locator('.reader-copy')).toBeVisible();
  await expect(page.locator('.reader-copy')).toHaveText('复制链接');
  await expect(page.locator('#history .message').first()).toBeVisible();
  await expect(page.locator('#history .message-body table')).toHaveCount(1);
  await expect(page.locator('#history .md-code')).toHaveCount(1);
  await expect(page.locator('.continuation-bar')).toBeVisible();
  await expect(page.locator('.reader-prompts-toggle')).toHaveText('只看提问');
  await page.locator('.conversation-info > summary').click();
  await expect(page.locator('.reader-exclude')).toHaveText('排除共享');
  await page.locator('.reader-exclude').click();
  await expect(page.locator('.reader-exclude')).toHaveText('已排除共享',{timeout:10_000});
  await page.locator('.reader-exclude').click();
  await expect(page.locator('.reader-exclude')).toHaveText('排除共享',{timeout:10_000});
  await page.locator('.conversation-info > summary').click();
  assert.equal(await page.locator('.message-composer').count(),0,'reader must not expose a composer');
  assert.equal(await page.locator('textarea').evaluateAll(elements=>elements.filter(element=>element.offsetParent!==null).length),0,'reader has no editable input');
  const continuation=page.getByRole('region',{name:'续聊',exact:true});
  const copyContext=continuation.getByRole('button',{name:'复制前情',exact:true});
  await copyContext.click();
  await expect(continuation.getByRole('status')).toHaveText('已复制，可粘贴到新对话。');
  await expect(copyContext).toBeFocused();
  const copiedContext=await page.evaluate(()=>navigator.clipboard.readText());
  const contextSource=JSON.parse(copiedContext.split('\n').at(-1));
  assert.equal(contextSource.source.uid,await page.locator('#detail').getAttribute('data-uid'));
  assert.deepEqual(contextSource.events.map(event=>event.kind),['message.user','message.assistant']);
  assert.equal(launches.length,0,'copy alone does not open an application');
  const copyAndOpen=continuation.getByRole('button',{name:'复制并打开',exact:true});
  const targetMenu=continuation.getByRole('group',{name:'选择要打开的 AI 工具'});
  const [targetKind,targetName]=contextSource.source.harness==='zcode'?['dsh','DSH']:['zcode','ZCode'];
  await page.evaluate(()=>navigator.clipboard.writeText('before handoff'));
  await copyAndOpen.click();
  await expect(targetMenu.getByRole('button')).toHaveText(['Codex','DSH','ZCode','Claude','Antigravity']);
  assert.equal(launches.length,0,'opening the chooser does not launch an application');
  assert.equal(await page.evaluate(()=>navigator.clipboard.readText()),'before handoff');
  await shot('copy-open-targets-1440');
  await targetMenu.getByRole('button',{name:targetName,exact:true}).click();
  await expect(continuation.getByRole('status')).toContainText('已复制并打开 '+targetName);
  await expect(copyAndOpen).toBeFocused();
  assert.deepEqual(launches,[{harness:targetKind,clipboard:copiedContext}]);
  fail.open=true;
  await copyAndOpen.click();
  await targetMenu.getByRole('button',{name:'Codex',exact:true}).click();
  await expect(continuation.getByRole('status')).toHaveText('前情已复制。找不到桌面应用。');
  assert.equal(await page.evaluate(()=>navigator.clipboard.readText()),copiedContext);
  assert.equal(launches[1]?.harness,'codex');
  fail.open=false;
  await page.evaluate(()=>{
    navigator.clipboard.__originalWriteText=navigator.clipboard.writeText;
    navigator.clipboard.writeText=()=>Promise.reject(new Error('denied'));
  });
  await copyAndOpen.click();
  await targetMenu.getByRole('button',{name:'Antigravity',exact:true}).click();
  await expect(continuation.getByRole('status')).toContainText('无法自动复制');
  await expect(continuation.locator('textarea')).toBeFocused();
  assert.equal(launches.length,2,'a denied clipboard does not open an application');
  await page.evaluate(()=>{
    navigator.clipboard.writeText=navigator.clipboard.__originalWriteText;
    delete navigator.clipboard.__originalWriteText;
  });
  await copyContext.click();
  await expect(continuation.locator('textarea')).toBeHidden();
  await page.locator('.reader-copy').click();
  await expect(page.locator('#toast')).toBeVisible();
  const clipboard=await page.evaluate(()=>navigator.clipboard.readText());
  assert.ok(clipboard.includes('uid='),'reader copy button copies a uid deep link');
  assert.ok(clipboard.includes('view=library'));
  const firstMessage=page.locator('#history .message.user').first();
  const messageCopy=firstMessage.getByRole('button',{name:'复制正文',exact:true});
  const [messageBody,copyBounds]=await Promise.all([firstMessage.locator('.message-body').boundingBox(),messageCopy.boundingBox()]);
  assert.ok(messageBody&&copyBounds&&copyBounds.y>=messageBody.y+messageBody.height,'message actions are below the body');
  await messageCopy.click();
  assert.equal(await page.evaluate(()=>navigator.clipboard.readText()),'继续完善项目登录流程。');
  await firstMessage.getByRole('button',{name:'复制消息链接',exact:true}).click();
  const messageLink=new URL(await page.evaluate(()=>navigator.clipboard.readText()));
  assert.equal(messageLink.searchParams.get('event'),await firstMessage.getAttribute('data-event-id'));
  assert.equal(messageLink.hash,'');
  await page.goto(messageLink.href);
  await expect(page.locator('#history .message')).toHaveCount(1);
  await expect(page.locator('#history .message-body')).toHaveText('继续完善项目登录流程。');
  await page.reload();
  await expect(page.locator('#history .message')).toHaveCount(1);
  await page.getByRole('button',{name:'查看整段会话',exact:true}).click();
  await expect(page.locator('#history .message')).toHaveCount(2);
  log('去看看对话记录→项目筛选生效；行是 <a>；阅读器 markdown/表格/代码正确；复制链接含 uid；无 composer');

  // search with no result -> empty state -> clear
  const search=page.locator('#session-search');
  await search.fill('没有匹配的正文');
  await expect(page.locator('.session-item')).toHaveCount(0,{timeout:15_000});
  await expect(page.locator('.session-list')).toContainText('没有匹配的会话');
  await page.screenshot({path:join(review,'library-search-empty-1440.png'),fullPage:true});
  screenshots.push('library-search-empty-1440.png');
  await search.press('Escape');
  await expect(page.locator('.session-item')).toHaveCount(4);
  const readerHref=await page.locator('.session-item .session-open').first().getAttribute('href');
  assert.ok(readerHref,'reader deep link captured');
  const readerUrl=ui.origin+readerHref;
  log('会话检索无结果空态，Esc 恢复列表');

  // ---------- 5. settings page ----------
  await page.locator('#settings').click();
  await expect(page.locator('#page-title')).toHaveText('设置');
  const agentKinds=['antigravity','codex','dsh','zcode','claude','claude-code'];
  const agentSwitch=(kind,key)=>page.locator('.agent-setting-row[data-agent="'+kind+'"]').getByRole('switch').nth(key==='collect'?0:1);
  await expect(page.getByRole('switch')).toHaveCount(12);
  for(const kind of agentKinds){
    for(const key of ['collect','share']){
      const control=agentSwitch(kind,key);
      await expect(control).toHaveAttribute('aria-checked','true');
      await control.click();
      await expect(control).toHaveAttribute('aria-checked','false');
      await expect(control).toBeEnabled();
    }
  }
  await page.reload();
  for(const kind of agentKinds)for(const key of ['collect','share'])await expect(agentSwitch(kind,key)).toHaveAttribute('aria-checked','false');
  await page.locator('.workspace').evaluate(el=>el.scrollTop=0);
  await shot('agent-settings-paused-1440');
  await page.locator('.main-navigation a[data-view="integration"]').click();
  await expect(page.locator('.sharing-client-word').filter({hasText:'已暂停读取'})).toHaveCount(6);
  await page.locator('.sharing-client[data-client="codex"]').getByRole('button',{name:'前往设置'}).click();
  await expect(page.locator('#agents-heading')).toBeVisible();
  fail.agent=true;
  await agentSwitch('codex','share').click();
  await expect(page.getByRole('alert').filter({hasText:'设置暂时无法保存'})).toBeVisible();
  await expect(agentSwitch('codex','share')).toHaveAttribute('aria-checked','false');
  await shot('agent-settings-error-1440');
  await page.getByRole('button',{name:'重新读取设置'}).click();
  await expect(page.getByRole('alert').filter({hasText:'设置暂时无法保存'})).toHaveCount(0);
  await expect(agentSwitch('codex','share')).toBeFocused();
  for(const kind of agentKinds){
    for(const key of ['collect','share']){
      const control=agentSwitch(kind,key);
      await control.click();
      await expect(control).toHaveAttribute('aria-checked','true');
      await expect(control).toBeEnabled();
    }
  }
  const keyboardSwitch=agentSwitch('codex','share');
  await keyboardSwitch.focus();await page.keyboard.press('Space');
  await expect(keyboardSwitch).toHaveAttribute('aria-checked','false');
  await expect(keyboardSwitch).toBeFocused();
  await page.keyboard.press('Space');
  await expect(keyboardSwitch).toHaveAttribute('aria-checked','true');
  log('六个 Agent 的 12 个开关可单独保存；刷新保留、项目页暂停、失败恢复与键盘操作正确');
  await expect(page.locator('#sources')).toBeVisible();
  await expect(page.locator('#sources .source-row')).toHaveCount(4);
  await expect(page.getByRole('button',{name:'立即检查所有来源'})).toBeVisible();
  await expect(page.locator('.settings-feedback')).toHaveAttribute('aria-live','polite');
  await page.getByRole('button',{name:'立即检查所有来源'}).click();
  await expect(page.locator('.settings-feedback')).toContainText('已提交检查任务',{timeout:20_000});
  await expect(page.locator('.settings-feedback')).toContainText('来源状态已更新',{timeout:20_000});
  await expect(page.locator('.settings-version')).toContainText('版本');
  await expect(page.locator('.settings-section').filter({hasText:'浏览器访问'})).toBeVisible();
  await expect(page.locator('.settings-section').filter({hasText:'关于'})).toBeVisible();
  await expect(page.locator('#about').getByRole('button',{name:'检查更新'})).toBeVisible();
  await expect(page.locator('#about').getByRole('link',{name:'打开发布页'})).toHaveAttribute('href','https://github.com/shy3130/sessora/releases');
  await page.locator('#about').getByRole('button',{name:'检查更新'}).click();
  await expect(page.locator('#about .chip')).toContainText('发现新版本 v0.2.0');
  await expect(page.locator('#about .settings-update-feedback')).toContainText('发现新版本 v0.2.0');
  await expect(page.locator('#about').getByRole('link',{name:'前往下载 v0.2.0'})).toHaveAttribute('href','https://github.com/shy3130/sessora/releases/tag/v0.2.0');
  await expect(page.locator('#settings')).toHaveClass(/has-update/);
  await page.locator('#storage .storage-disclosure > summary').click();
  await expect(page.locator('#storage .storage-metrics')).toContainText('主库');
  await page.locator('.storage-compact').click();
  await expect(page.locator('.storage-feedback')).toContainText('已完成整理',{timeout:15_000});
  await expect(page.locator('.settings-runtime')).toContainText('PID');
  await page.getByRole('button',{name:'打开使用帮助'}).click();
  await expect(page.locator('#dialog')).toHaveAttribute('open','');
  await expect(page.locator('#dialog-title')).toHaveText('使用帮助');
  await page.screenshot({path:join(review,'settings-help-1440.png'),fullPage:true});
  screenshots.push('settings-help-1440.png');
  await page.locator('#dialog-close').click();
  await expect(page.locator('#dialog')).not.toHaveAttribute('open','');
  log('设置页 #sources/4 个来源行/立即检查并确认状态刷新/帮助弹窗开合正常');

  // ?view=status deep link lands on settings sources and focuses the heading
  await page.goto(ui.origin+'/?view=status');
  await expect(page.locator('#page-title')).toHaveText('设置');
  await expect(page.locator('#sources-heading')).toBeFocused({timeout:15_000});
  await expect(page.locator('#sources .source-row')).toHaveCount(4);
  assert.equal(await page.evaluate(()=>location.hash),'#sources');
  log('?view=status 深链接落到设置页 sources 且 h2 聚焦');

  for(const [legacy,title] of [['home','对话与续聊'],['workbench','对话与续聊'],['tasks','对话与续聊']]){
    await page.goto(ui.origin+'/?view='+legacy);
    await expect(page.locator('#page-title')).toHaveText(title);
    assert.equal(await page.locator('.workbench,.message-composer').count(),0,'retired view markers absent');
  }
  log('旧视图 home/workbench/tasks 正确映射');

  // ---------- 6. viewport matrix: 1440 / 800 / 390 / 320 x integration/library/settings/reader ----------
  const viewports=[1440,800,390,320];
  for(const width of viewports){
    await page.setViewportSize({width,height:width===1440?1000:900});
    consoleErrors.length=0;
    // integration: shared state, plus the unshared sibling for visual review
    await page.goto(ui.origin+'/?view=integration');
    await expect(page.locator('.sharing-page')).toBeVisible();
    await expect(page.locator('.sharing-primary')).toHaveText('去看看对话记录',{timeout:20_000});
    await expect(page.locator('.sharing-detail-name')).toHaveText('示例项目');
    await noOverflow('integration-'+width);
    await page.locator('.sharing-list .sharing-project').filter({hasText:'第二个项目'}).click();
    await expect(page.locator('.sharing-primary')).toHaveText('一键连上常用工具');
    await noOverflow('integration-unshared-'+width);
    await shot('integration-unshared-'+width);
    await page.locator('.sharing-list .sharing-project').filter({hasText:'示例项目'}).click();
    await expect(page.locator('.sharing-primary')).toHaveText('去看看对话记录',{timeout:20_000});
    await shot('integration-'+width);
    // library: default home
    await page.goto(ui.origin+'/');
    const firstSession=page.locator('.session-item').first();
    await expect(firstSession.locator('.session-project-name')).toHaveText('示例项目',{timeout:20_000});
    await expect(firstSession.locator('.item-meta .badge')).toHaveText(/^(Claude|ZCode|DSH|Codex)$/);
    await projectBeforeAgent(page.locator('#home-project'),page.locator('#home-source'),'filters at '+width);
    await projectBeforeAgent(firstSession.locator('.session-project-name'),firstSession.locator('.item-meta .badge'),'list row at '+width);
    await noOverflow('library-'+width);
    if(width===1440){
      await page.locator('#session-search').fill('没有匹配的正文');
      await expect(page.locator('.session-item')).toHaveCount(0,{timeout:15_000});
      await shot('library-search-empty-'+width);
      await page.locator('#session-search').press('Escape');
      await expect(page.locator('.session-item').first()).toBeVisible();
    }
    await shot('library-'+width);
    // settings
    await page.goto(ui.origin+'/?view=settings');
    await expect(page.locator('#sources .source-row')).toHaveCount(4,{timeout:20_000});
    await noOverflow('settings-'+width);
    await page.locator('.settings-page').evaluate(el=>el.closest('.workspace').scrollTop=0);
    await shot('agent-settings-'+width);
    if(width<=390){
      await page.locator('.agent-setting-row[data-agent="claude-code"]').scrollIntoViewIfNeeded();
      await shot('agent-settings-'+width+'-lower');
    }
    if(width===1440){
      await page.getByRole('button',{name:'打开使用帮助'}).click();
      await expect(page.locator('#dialog')).toHaveAttribute('open','');
      await shot('settings-help-'+width);
      await page.locator('#dialog-close').click();
      await expect(page.locator('#dialog')).not.toHaveAttribute('open','');
    }
    await shot('settings-'+width);
    // reader via uid deep link
    await page.goto(readerUrl);
    await expect(page.locator('#detail .reader-head')).toBeVisible({timeout:20_000});
    await expect(page.locator('.continuation-bar')).toBeVisible();
    const userHeader=page.locator('#history .message.user .message-head').first();
    await expect(userHeader.locator('.avatar')).toHaveText('我');
    await expect(userHeader.locator('.avatar')).not.toHaveAttribute('aria-hidden','true');
    await expect(userHeader.locator('.author')).toHaveCount(0);
    if(width===320){
      const footer=await page.locator('.continuation-bar').boundingBox();
      assert.ok(footer&&footer.height<100,'continuation buttons fit in a compact footer on small screens');
      await copyAndOpen.press('Enter');
      await expect(targetMenu.getByRole('button',{name:'Codex',exact:true})).toBeFocused();
      await noOverflow('copy-open-targets-320');
      await shot('copy-open-targets-320');
      await page.keyboard.press('Escape');
      await expect(targetMenu).toBeHidden();
      await expect(copyAndOpen).toBeFocused();
      await expect(page.locator('#workspace')).toHaveClass(/detail-open/);
      for(const action of await page.locator('#history .message.user .message-actions .icon-button').all()){
        const bounds=await action.boundingBox();
        assert.ok(bounds&&bounds.width>=44&&bounds.height>=44,'message actions have 44px touch targets');
      }
    }
    const readerMeta=page.locator('.conversation-meta');
    await expect(readerMeta.locator('.session-project-name')).toHaveText('示例项目');
    await projectBeforeAgent(readerMeta.locator('.reader-project'),readerMeta.locator('.badge'),'reader at '+width);
    await noOverflow('reader-'+width);
    await shot('reader-'+width);
    if(consoleErrors.length)throw new Error('console errors at '+width+'px: '+JSON.stringify(consoleErrors));
  }
  log('1440/800/390/320 下四页无横向溢出，项目与 Agent 在三个位置同排且顺序一致');

  // ---------- mobile touch targets and motion/forced-colors fallbacks ----------
  await page.setViewportSize({width:390,height:900});
  await page.goto(ui.origin+'/?view=integration');
  await expect(page.locator('.sharing-primary')).toBeVisible();
  for(const locator of [page.locator('.sharing-primary'),page.locator('.nav-item[data-view="library"]'),page.locator('#settings')]){
    const box=await locator.boundingBox();
    assert.ok(box&&box.height>=44,'mobile touch target >= 44px');
  }
  await page.emulateMedia({reducedMotion:'reduce',forcedColors:'active'});
  await expect(page.locator('.sharing-primary')).toBeVisible();
  assert.equal(await page.locator('.sharing-primary').evaluate(element=>getComputedStyle(element).transitionDuration),'0s','reduced motion disables transitions');
  assert.ok(Number.parseInt(await page.locator('.sharing-primary').evaluate(element=>getComputedStyle(element).borderTopWidth),10)>=2,'forced colors keeps a visible primary border');
  await page.emulateMedia({reducedMotion:null,forcedColors:null});
  log('移动端 44px 触控、reduced-motion、forced-colors 兜底生效');

  // A newly installed source can be discovered, and a custom directory can
  // be registered from Settings while the same daemon keeps running.
  const discoveryDir=join(user,'.codex'),manualDir=join(user,'自定义日志'),unsupportedDir=join(user,'新版日志');
  const codexId='11111111-1111-4111-8111-111111111111';
  for(const dir of [discoveryDir,manualDir,unsupportedDir]){
    const sessions=join(dir,'sessions');
    mkdirSync(sessions,{recursive:true});
    writeFileSync(join(sessions,'rollout-test-'+codexId+'.jsonl'),[
      {type:'session_meta',payload:{id:codexId,cwd:exampleDir,cli_version:dir===unsupportedDir?'99.0.0':'0.174.0-alpha.17'}},
      {type:'event_msg',payload:{type:'user_message',message:'已从新来源读取会话'}}
    ].map(row=>JSON.stringify(row)).join('\n')+'\n');
  }
  await page.goto(ui.origin+'/?view=settings#sources');
  const sources=page.locator('#sources');
  await sources.getByRole('button',{name:'重新发现来源'}).click();
  const discovered=sources.locator('.source-row').filter({has:page.getByText(discoveryDir,{exact:true})});
  await expect(discovered).toContainText('已收录 1 段会话');
  const empty=sources.locator('.source-row').filter({has:page.getByText(join(user,'.dsh'),{exact:true})});
  await expect(empty).toContainText('暂无本地会话');
  await sources.getByRole('button',{name:'添加来源'}).click();
  await expect(sources.getByLabel('工具',{exact:true})).toBeFocused();
  await expect(sources.getByLabel('日志目录')).toBeVisible();
  for(const width of [1440,320]){
    await page.setViewportSize({width,height:900});
    await noOverflow('source-add-'+width);
    await shot('source-add-'+width);
  }
  await sources.getByLabel('日志目录').fill('~/找不到的来源');
  await sources.getByRole('button',{name:'添加并检查'}).click();
  await expect(sources.getByRole('alert')).toContainText('找不到这个目录');
  await sources.getByLabel('日志目录').fill('~/自定义日志');
  await sources.getByRole('button',{name:'添加并检查'}).click();
  const manual=sources.locator('.source-row').filter({has:page.getByText(manualDir,{exact:true})});
  await expect(manual).toContainText('已收录 1 段会话');
  await expect(sources.getByRole('button',{name:'添加来源'})).toBeFocused();
  await sources.getByRole('button',{name:'添加来源'}).click();
  await sources.getByLabel('日志目录').fill('~/新版日志');
  await sources.getByRole('button',{name:'添加并检查'}).click();
  const unsupported=sources.locator('.source-row').filter({has:page.getByText(unsupportedDir,{exact:true})});
  await expect(unsupported).toContainText('日志格式不支持');
  log('设置页可发现新安装的工具、手动添加目录，并验证收录结果');

  // Message links remain usable outside the latest page and the current project filter.
  const oldText='一条早于最近一百条的消息';
  const oldUid='codex:linked-history';
  const deepHistory=Array.from({length:106},(_,index)=>({
    key:'message-'+index,part:'text',order:index,kind:index%2?'message.assistant':'message.user',
    text:index===0?oldText:'会话测试第 '+index+' 条消息'
  }));
  await ingest('codex',oldUid,'linked-history',secondDir,'消息定位测试',60,deepHistory);
  await page.setViewportSize({width:1440,height:900});
  const groups=await client.call('sessions.groups');
  const secondKey=groups.groups.find(group=>group.directories.includes(secondDir)).key;
  const oldReader=new URLSearchParams({view:'library',group:secondKey,uid:oldUid,native:'linked-history'});
  await page.goto(ui.origin+'/?'+oldReader);
  await expect(page.locator('#history .message')).toHaveCount(100);
  await expect(page.getByText(oldText,{exact:true})).toHaveCount(0);
  await page.getByRole('button',{name:'加载更早的消息',exact:true}).click();
  const oldMessage=page.locator('#history .message').filter({hasText:oldText});
  await oldMessage.getByRole('button',{name:'复制消息链接',exact:true}).click();
  const oldLink=new URL(await page.evaluate(()=>navigator.clipboard.readText()));
  await page.evaluate(key=>localStorage.setItem('sessora-last-project',key),projectKey);
  const exactRead=page.waitForRequest(request=>request.url().endsWith('/api/rpc')&&request.postDataJSON()?.method==='sessions.get');
  await page.goto(oldLink.href);
  assert.equal((await exactRead).postDataJSON().params.uid,oldUid);
  await expect(page.locator('#history .message')).toHaveCount(1);
  await expect(page.locator('#history .message-body')).toHaveText(oldText);
  log('消息操作位于正文下方，旧消息链接可跨项目筛选直接打开');

  // Exercise the installed JavaScript adapter against the Rust DSH hook. The
  // host object stands in for DSH, so this never opens a model conversation.
  const listeners=new Map(),tools=new Map(),warnings=[],cleanup=[];
  applyDsh({
    on:(event,listener)=>listeners.set(event,listener),
    tools:{register:tool=>tools.set(tool.name,tool)},
    workingDirectory:{ensure:async()=>exampleDir},
    get:()=>null,logger:{warn:warning=>warnings.push(warning)},
    effect:effect=>cleanup.push(effect()),
  },{home});
  try{
    const agent={id:'dsh-native-smoke',session:{header:{cwd:exampleDir}}};
    const input={agent,signal:new AbortController().signal};
    const next=()=>({kind:'allow',messages:[{role:'user',content:[{type:'text',text:'继续登录流程'}]}]});
    const step=listeners.get('agent/pre-step');
    const offered=await step(input,next);
    assert.equal(offered.messages.at(-1).source.kind,'sessora-context');
    assert.ok(offered.messages.at(-1).content[0].text.includes('已从新来源读取会话'));
    assert.equal((await step(input,next)).messages.length,1,'A later step without new content should stay quiet');
    const search=await tools.get('sessora_search').execute({q:'项目登录流程'},input);
    const hits=JSON.parse(search.json).hits;
    assert.ok(hits.length>0);
    assert.ok(hits.every(hit=>hit.uid.endsWith(':0')),'DSH can only read the selected project');
    const read=await tools.get('sessora_read').execute({uid:hits[0].uid,event_id:hits[0].event_id},input);
    assert.ok(JSON.parse(read.json).events[0].text.includes('项目登录流程'));
    const settings=await client.call('agents.settings.get');
    const paused=await client.call('agents.settings.set',{harness:'dsh',share:false,base_revision:settings.revision});
    assert.equal((await step(input,next)).messages.length,1);
    await assert.rejects(tools.get('sessora_search').execute({q:'项目登录流程'},input),{code:'SHARING_DISABLED'});
    await client.call('agents.settings.set',{harness:'dsh',share:true,base_revision:paused.revision});
    await listeners.get('agent/disposed')(input);
    assert.deepEqual(warnings,[]);
    log('DSH 宿主插件通过 Rust 读取原文和增量，项目隔离与暂停生效');
  }finally{for(const dispose of cleanup)dispose();}

  // ---------- 7b. retired channels, unexpected RPCs, console, external ----------
  const retired=rpcCalls.filter(method=>method.startsWith('messages.')||method.startsWith('collab.')||method==='handoff.send');
  assert.deepEqual(retired,[],'UI must never call a retired execution channel');
  const allowed=new Set(['handoff.prepare','info','app.update.check','ui.summary','db.metrics','maintenance.cleanup','project.create','project.resolve','project.context','project.sharing.get','sharing.receipts','activity.list','integration.open','integration.connect','integration.status','integration.overview','sessions.get','sessions.groups','sessions.list','sessions.read','sessions.search','sessions.exclude','sync.status','ingest.refresh','sources.discover','sources.add','agents.settings.get','agents.settings.set']);
  const unexpected=[...new Set(rpcCalls.filter(method=>!allowed.has(method)))];
  assert.deepEqual(unexpected,[],'UI RPCs stay inside the server allow-list');
  assert.deepEqual(external,[],'no external network requests');
  assert.deepEqual(pageErrors,[],'no uncaught page errors');
  assert.deepEqual(consoleErrors,[],'no console errors');
  log('released RPC/外部请求/console/pageerror 均为 0');

  const summary={
    result:'pass',
    steps:steps.length,
    rpc_methods:[...new Set(rpcCalls)].sort(),
    integration_connect_writes:writes.map(write=>write.harness||'dsh'),
    viewports,
    views:['integration','library','settings','reader'],
    external_requests:external.length,
    retired_rpc_calls:retired.length,
    console_errors:consoleErrors.length,
    page_errors:pageErrors.length,
    screenshots
  };
  console.log(JSON.stringify(summary,null,2));
}finally{
  await browser.close().catch(()=>{});
  await close();
  rmSync(fixtureRoot,{recursive:true,force:true});
  rmSync(temporaryDir,{recursive:true,force:true});
}
