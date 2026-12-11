// Exercise the shipped renderer through session history, pagination, search and native replies.
import {chromium,expect} from '@playwright/test';
import {mkdtempSync,mkdirSync,writeFileSync,rmSync,realpathSync} from 'node:fs';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {randomUUID} from 'node:crypto';
import {startFixture} from './ui-fixture.ts';
mkdirSync(join(import.meta.dirname,'../.impeccable/audit'),{recursive:true});
const root=realpathSync(mkdtempSync(join(tmpdir(),'sessora-markdown-'))),home=join(root,'center'),cwd=join(root,'project');mkdirSync(home);mkdirSync(cwd);
writeFileSync(join(home,'config.json'),JSON.stringify({version:1,poll_ms:60000,sources:[]}));
const {store,client,close}=await startFixture(home,join(root,'user'));
const browser=await chromium.launch(),context=await browser.newContext({viewport:{width:1280,height:900}}),page=await context.newPage();
const errors:string[]=[],externalRequests:string[]=[];
page.on('pageerror',error=>errors.push(error.message));page.on('request',request=>{if(new URL(request.url()).hostname!=='127.0.0.1')externalRequests.push(request.url());});
const code='const message = "<img src=x onerror=alert(1)>";\nconsole.log(message);';
const answer=['# Markdown 会话示例','','这里有 **加粗**、*斜体*、~~删除线~~，以及 `pnpm check`。','转义符 \\*原样显示\\*，实体 &amp;、&lt;、&copy;。','','## 实现进展','','- 标题和列表','  - 嵌套列表','- [x] 已经完成','- [ ] 继续验证','','3. 第三项','4. 第四项','','> 保留来源，核对当前项目文件。','','| 功能 | 状态 | 下一步 |','| :--- | :---: | ---: |','| 普通会话 | **已适配** | 复核窄窗口 |','| 共享历史 | 已适配 | 检查分页 |','','```js',code,'```','','---','','[安全链接](https://example.com/?a=1&amp;b=2)','[恶意链接](javascript:alert%281%29)','[实体混淆](java&#x73;cript:alert%281%29)','[本地文件](/Users/example/project/README.md)','![示例图片](https://example.com/hidden-tracker.png)','','<img src=x onerror="window.markdownExecuted=true">','<script>window.markdownExecuted=true</script>'].join('\n');
const longCode='```text\n'+'完整正文包含逐行代码。\n'.repeat(4000)+'```\n\n## 分页已补齐\n\n**结束标记**';
async function add(source:string,native:string,title:string,text:string){
 await store.call('source.upsert',{id:source,harness:source,root_path:root});await store.call('source.status',{source_id:source});
 const ts=new Date().toISOString();
 await store.call('ingest.begin',{run:native,replace:true,session:{id:source+':'+native,source_id:source,native_id:native,cwd,title,updated_at:new Date().toISOString()}});
 await store.call('ingest.stage',{run:native,events:[{key:'user',part:'text',order:0,kind:'message.user',ts,text:'请用 **Markdown** 整理项目进展。'},{key:'answer',part:'text',order:1,kind:'message.assistant',ts,text},{key:'tool',part:'text',order:2,kind:'tool.result',ts,text:'**工具原文** <img src=x onerror=alert(1)>'}]});
 await store.call('ingest.finish',{run:native,source_id:source,stream:native,cursor:{offset:3}});
}
try{
 await add('codex','formatted','Markdown 功能验证',answer);await add('dsh','long','长正文分页',longCode);
 const project=await client.call('project.create',{root:cwd,name:'Markdown 示例'}),ui=await client.call('ui.start');
 const libraryUrl=new URL(ui.url);libraryUrl.searchParams.set('view','library');await page.goto(libraryUrl.href);await page.locator('.session-item').filter({hasText:'Markdown 功能验证'}).click();
 const body=page.locator('.message.assistant .message-body');
 await expect(body.getByRole('heading',{name:'Markdown 会话示例',exact:true})).toBeVisible();
 await expect(body.locator('strong').first()).toHaveText('加粗');await expect(body.locator('em')).toHaveText('斜体');await expect(body.locator('del')).toHaveText('删除线');
 await expect(body.locator('li li')).toHaveText('嵌套列表');await expect(body.locator('input[type=checkbox]')).toHaveCount(2);await expect(body.locator('input[type=checkbox]').first()).toBeChecked();
 await expect(body.locator('ol')).toHaveAttribute('start','3');await expect(body.locator('table')).toHaveCount(1);await expect(body.locator('blockquote')).toContainText('保留来源');
 await expect(body).toContainText('转义符 *原样显示*，实体 &、<、©。');
 const safe=body.getByRole('link',{name:'安全链接',exact:true});await expect(safe).toHaveAttribute('href','https://example.com/?a=1&b=2');await expect(safe).toHaveAttribute('rel','noopener noreferrer');
 await expect(body.getByRole('link',{name:'恶意链接',exact:true})).toHaveCount(0);await expect(body.getByRole('link',{name:'实体混淆',exact:true})).toHaveCount(0);await expect(body.getByRole('link',{name:'本地文件',exact:true})).toHaveCount(0);await expect(body.getByText('本地文件',{exact:true})).toHaveAttribute('title','/Users/example/project/README.md');
 await expect(body.locator('img,script,iframe,svg,object')).toHaveCount(0);await expect(body).toContainText('<img src=x');
 await expect(body.locator('.md-code code')).toHaveText(code);await context.grantPermissions(['clipboard-read','clipboard-write']);await body.getByRole('button',{name:'复制代码',exact:true}).click();await expect(body.locator('.md-copy-status')).toHaveText('已复制');
 if(await page.evaluate(()=>navigator.clipboard.readText())!==code)throw new Error('Code copy changed source text');
 await page.screenshot({path:join(import.meta.dirname,'../.impeccable/audit/ui-markdown-desktop.png')});
 for(const width of [479,320]){
  await page.setViewportSize({width,height:900});if(await page.locator('#catalog').isVisible())await page.locator('.session-item').filter({hasText:'Markdown 功能验证'}).click();await expect(body.locator('table')).toBeVisible();
  if(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth))throw new Error('Markdown overflows at '+width);
  await page.screenshot({path:join(import.meta.dirname,'../.impeccable/audit/ui-markdown-'+width+'.png')});
  await page.getByRole('button',{name:'返回列表',exact:true}).click();
 }
 await page.setViewportSize({width:1280,height:900});await page.locator('.session-item').filter({hasText:'长正文分页'}).click();
 const longBody=page.locator('.message.assistant .message-body');await expect(longBody.locator('.md-code code')).toHaveCount(1);
 for(let count=0;count<6&&await page.getByRole('button',{name:'继续读取完整正文',exact:true}).count();count++){
  const more=page.getByRole('button',{name:'继续读取完整正文',exact:true}),read=page.waitForResponse(response=>response.url().endsWith('/api/rpc')&&response.request().postDataJSON().method==='sessions.read');await more.click();await read;
  await expect(page.locator('.message-actions button:disabled')).toHaveCount(0);
 }
 await expect(longBody.getByRole('heading',{name:'分页已补齐',exact:true})).toBeVisible();await expect(longBody.locator('strong')).toHaveText('结束标记');
 await page.locator('.session-item').filter({hasText:'Markdown 功能验证'}).click();await page.getByRole('searchbox',{name:'查找会话'}).fill('Markdown 会话示例');await expect(page.locator('.search-result')).toHaveCount(1);await page.locator('.search-result').click();await expect(page.locator('#dialog-body .message-body h2').first()).toHaveText('Markdown 会话示例');await page.getByRole('button',{name:'关闭',exact:true}).click();
 if(await page.evaluate(()=>!!window['markdownExecuted']))throw new Error('History executed as HTML');if(errors.length)throw new Error(errors.join('\n'));if(externalRequests.length)throw new Error('Markdown loaded external resources');
 const report={synthetic:true,browser_errors:errors.length,external_requests:externalRequests.length,headings:true,lists:true,tables:true,code_source_copy:true,paginated_markdown:true,search_original:true,raw_html_escaped:true,unsafe_links_inert:true,mobile_widths:[479,320]};
 writeFileSync(join(import.meta.dirname,'../.impeccable/audit/markdown-ui.json'),JSON.stringify(report,null,2)+'\n');console.log(report);
}catch(error){await page.screenshot({path:join(import.meta.dirname,'../.impeccable/audit/ui-markdown-failure.png')});throw error;}
finally{await browser.close();await close();rmSync(root,{recursive:true,force:true});}
