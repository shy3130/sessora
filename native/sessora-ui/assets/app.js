// Application shell: browser session, routing, header, status stream and page mounting.
// Each page lives in its own module and receives the workspace element to fill.
import { configure, loadGroups, setHeading, state, node, toast, errorText, retryPanel, empty, button, setText, copyText } from './core.js';
import { mountLibrary } from './library.js';
import { mountSharing } from './sharing.js';
import { mountSettings } from './settings.js';

document.documentElement.dataset.theme='workspace';

const $=id=>document.getElementById(id);
const knownSources=new Set(['codex','dsh','zcode','claude','antigravity']);
const initialRoute=new URLSearchParams(location.search);
const fragment=new URLSearchParams(location.hash.slice(1));
let access=fragment.get('access')||sessionStorage.getItem('sessora-access');
let authorized=false,startGeneration=0,booted=false,controller=null;

function authHeaders(){return access?{Authorization:'Bearer '+access}:{};}

async function rpc(method,params={}){
  let response,data;
  try{
    response=await fetch('/api/rpc',{method:'POST',headers:{'Content-Type':'application/json',...authHeaders()},credentials:'same-origin',body:JSON.stringify({method,params}),signal:AbortSignal.timeout(15000)});
  }catch(failure){
    const error=new Error(failure.name==='TimeoutError'?'请求等待过久，请重试。':'无法连接 Sessora，服务恢复后可重试。');
    error.code='UNAVAILABLE';throw error;
  }
  try{data=await response.json();}catch{throw new Error('服务暂时无法返回有效结果，请稍后重试。');}
  if(!response.ok||data.error){
    const error=new Error(data.message||data.error||'请求失败，请检查来源与同步状态后重试。');
    error.code=data.error;throw error;
  }
  return data.result;
}
async function run(action){
  try{return await action();}
  catch(error){
    if(error.code==='UNAUTHORIZED'){showAccessRequired(true);return;}
    toast(errorText(error));
  }
}
configure({rpc,run,navigate:(view,options)=>switchView(view,options||{}),syncRoute:()=>syncRoute()});

const VIEWS={
  library:{title:'对话与续聊',description:'',mount:mountLibrary},
  integration:{title:'连接 AI 工具',description:'',mount:mountSharing},
  settings:{title:'设置',description:'',mount:mountSettings}
};
const LEGACY={home:'library',workbench:'library',tasks:'library',status:'settings'};

function activeView(){return state.view;}

function renderNavigation(){
  const view=activeView();
  for(const link of document.querySelectorAll('[data-view]')){
    const current=link.dataset.view===view;
    link.classList.toggle('active',current);
    if(link.tagName==='A'){if(current)link.setAttribute('aria-current','page');else link.removeAttribute('aria-current');}
    else link.setAttribute('aria-pressed',String(current));
  }
}

function syncRoute(){
  const params=new URLSearchParams();
  if(state.view!=='library')params.set('view',state.view);
  if(state.group)params.set('group',state.group.key);
  if(state.view==='library'){
    if(state.source)params.set('source',state.source);
    if(state.q)params.set('q',state.q);
    if(state.native){params.set('uid',state.native.id);params.set('native',state.native.native_id);}
    if(state.linkedEvent)params.set('event',state.linkedEvent);
  }
  const hash=state.view==='settings'&&state.settingsFocus?'#'+state.settingsFocus:'';
  const next=location.pathname+(params.toString()?'?'+params.toString():'')+hash;
  const current=location.pathname+location.search+location.hash;
  if(next!==current)history.replaceState(null,'',next);
}

async function switchView(requested,options={}){
  if(!authorized){showAccessRequired();return;}
  let view=LEGACY[requested]||requested;
  if(!VIEWS[view])view='library';
  const previous=state.view;
  if(view==='settings')state.settingsFocus=options.focus||state.settingsFocus;
  controller?.destroy?.();controller=null;
  state.view=view;state.native=null;state.events=[];state.eventCursor=null;state.linkedEvent=null;state.searchHits=[];state.searchError=null;state.epoch++;
  document.documentElement.dataset.page=view;
  document.title=view==='integration'?'Sessora · 会话共享':view==='library'?'会话记录 · Sessora':'设置 · Sessora';
  renderNavigation();
  setHeading(VIEWS[view].title,VIEWS[view].description);
  const workspace=$('workspace');
  workspace.className='workspace '+view;
  workspace.replaceChildren(node('div',{class:'loading',role:'status'},'正在读取…'));
  syncRoute();
  try{
    controller=await VIEWS[view].mount(workspace,options)||null;
  }catch(error){
    if(error.code==='UNAUTHORIZED'){showAccessRequired(true);return;}
    workspace.replaceChildren(retryPanel('这个页面暂时没有读出来',error,()=>switchView(view,options)));
  }
  if(booted&&previous!==view)$('page-title')?.focus({preventScroll:true});
}

function connectionStatus(message,status){setText($('connection'),message);$('connection').dataset.state=status;}

function updateSummary(summary){
  const previous=state.summary;state.summary=summary;
  controller?.onSummary?.(summary,previous);
}

async function focusSearch(){
  if(state.view!=='library')await switchView('library');
  $('workspace').classList.remove('detail-open');
  controller?.focusSearch?.();
}

function showAccessRequired(expired=false){
  authorized=false;controller?.destroy?.();controller=null;streamAbort?.abort();
  document.body.dataset.authorized='false';
  document.documentElement.dataset.page='library';
  connectionStatus('此浏览器尚未授权','unauthorized');
  setHeading('连接本机会话中心','每个浏览器首次连接一次，以后直接打开首页。');
  document.title='连接 Sessora';
  const workspace=$('workspace');
  workspace.className='workspace single';
  const content=empty(expired?'需要重新连接此浏览器':'此浏览器尚未连接 Sessora','请在这个浏览器打开一次完整的本机授权链接。连接后，30 天内可直接使用普通首页地址，也可打开新标签页。');
  content.append(
    node('p',{class:'notice'},'在已经打开 Sessora 的窗口，点「设置 → 使用帮助 → 复制浏览器访问链接」，然后在这个浏览器粘贴打开。'),
    node('details',{class:'disclosure'},node('summary',{},'维护者启动方式'),node('pre',{class:'code'},'pnpm sessora ui'),button('复制启动命令',()=>copyText('pnpm sessora ui','已复制启动命令'),'quiet'))
  );
  workspace.replaceChildren(content);
}

function showBootError(){
  if(document.querySelector('.boot-error'))return;
  const retry=node('button',{class:'button quiet',type:'button'},'重试');
  const box=node('div',{class:'boot-error'},node('span',{role:'alert'},'会话目录暂时没有读到，部分内容可能不完整。'),retry);
  retry.addEventListener('click',async()=>{
    retry.disabled=true;retry.textContent='正在重试…';
    try{updateSummary(await rpc('ui.summary'));await loadGroups();box.remove();document.getElementById('page-title')?.focus({preventScroll:true});await switchView(state.view,{focus:state.settingsFocus});}
    catch(error){retry.disabled=false;retry.textContent='重试';toast(errorText(error));}
  });
  $('workspace').before(box);
}

let streamAbort,reconnect=1000,streamActive=false,reconnectTimer;
async function subscribe(){
  if(document.hidden||!authorized||streamActive)return;
  clearTimeout(reconnectTimer);streamActive=true;streamAbort=new AbortController();
  try{
    const response=await fetch('/api/events',{headers:authHeaders(),credentials:'same-origin',signal:streamAbort.signal});
    if(response.status===401){showAccessRequired(true);return;}
    if(!response.ok)throw new Error('连接失败');
    connectionStatus('本机已连接','connected');reconnect=1000;
    const reader=response.body.getReader(),decoder=new TextDecoder();let pending='';
    while(true){
      const {value,done}=await reader.read();if(done)break;
      pending+=decoder.decode(value,{stream:true});let index;
      while((index=pending.indexOf('\n\n'))>=0){
        const chunk=pending.slice(0,index);pending=pending.slice(index+2);
        const line=chunk.split('\n').find(row=>row.startsWith('data: '));
        if(!line||!chunk.startsWith('event: status'))continue;
        try{updateSummary(JSON.parse(line.slice(6)));}catch{/* A malformed frame must not drop the stream. */}
      }
    }
  }catch(error){
    if(error.name==='AbortError'){if(!document.hidden&&authorized)reconnectTimer=setTimeout(()=>run(subscribe),0);return;}
    connectionStatus('连接中断，正在重试…','retrying');
  }finally{streamActive=false;}
  if(!document.hidden&&authorized){reconnect=Math.min(30000,reconnect*2);reconnectTimer=setTimeout(()=>run(subscribe),reconnect);}
}

document.addEventListener('visibilitychange',()=>{
  if(document.hidden){clearTimeout(reconnectTimer);streamAbort?.abort();}
  else{run(subscribe);controller?.refresh?.();}
});
document.addEventListener('click',event=>{
  const target=event.target.closest?.('[data-view]');
  if(!target)return;
  if(event.metaKey||event.ctrlKey||event.shiftKey||event.altKey||event.button!==0)return;
  event.preventDefault();
  const view=target.dataset.view;
  if(view==='library'&&state.view==='library'){state.source='';state.q='';state.native=null;}
  run(()=>switchView(view));
});
const readyPill=$('ready-clients');
readyPill?.addEventListener('click',event=>{
  if(event.metaKey||event.ctrlKey||event.shiftKey||event.altKey||event.button!==0)return;
  event.preventDefault();run(()=>switchView('integration'));
});
function paintReadyPill(){
  const pill=$('ready-clients');if(!pill)return;
  const summary=state.overview;
  if(!summary){pill.textContent='连接 AI 工具';pill.dataset.state='idle';return;}
  const projects=Array.isArray(summary.projects)?summary.projects:[];
  const activeTools=new Set();
  const toolLabels={antigravity:'Antigravity',codex:'Codex',dsh:'DSH',zcode:'ZCode',claude:'Claude','claude-code':'Claude Code'};
  for(const p of projects){
    for(const [k,v] of Object.entries(p.clients||{})){
      if(v?.saved)activeTools.add(k);
    }
  }
  if(summary.antigravity?.configured)activeTools.add('antigravity');
  const list=[...activeTools].map(k=>toolLabels[k]||k);
  if(!list.length){
    pill.textContent='待连接 AI 工具';
    pill.dataset.state='none';
    pill.title='去「连接 AI 工具」连上常用工具';
  }else if(list.length===1){
    pill.textContent=list[0]+' 已就绪';
    pill.dataset.state='ok';
    pill.title='已连接 '+list[0]+'，点此管理或添加其他工具';
  }else{
    pill.textContent=list[0]+' 等 '+list.length+' 个已就绪';
    pill.dataset.state='ok';
    pill.title='已连接：'+list.join('、');
  }
}
async function refreshReadyPill(){
  if(!authorized)return;
  try{
    const value=await rpc('integration.overview',{});
    state.overview=value;state.overviewError=null;
  }catch{
    // Leave prior summary if overview temporarily fails
  }
  paintReadyPill();
}
window.addEventListener('sessora:clients-changed',()=>{void refreshReadyPill();});
function paintUpdateIndicator(detail){
  const btn=$('settings');
  if(!btn)return;
  const has=Boolean(detail?.has_update&&detail?.latest_version);
  btn.classList.toggle('has-update',has);
  if(has)btn.title='发现新版本 v'+detail.latest_version+'，前往「设置 → 关于与版本更新」查看';
  else btn.removeAttribute('title');
}
window.addEventListener('sessora:update-status',event=>paintUpdateIndicator(event.detail));
document.addEventListener('keydown',event=>{
  if((event.metaKey||event.ctrlKey)&&event.key.toLowerCase()==='k'&&!$('dialog').open){event.preventDefault();run(focusSearch);}
});
$('dialog-close').addEventListener('click',()=>$('dialog').close());
$('dialog').addEventListener('click',event=>{
  if(event.target!==$('dialog'))return;
  const box=$('dialog').getBoundingClientRect();
  if(event.clientX<box.left||event.clientX>box.right||event.clientY<box.top||event.clientY>box.bottom)$('dialog').close();
});
window.addEventListener('hashchange',()=>{
  const next=new URLSearchParams(location.hash.slice(1));
  if(next.get('access')){access=next.get('access');run(start);}
});

async function start(){
  const generation=++startGeneration;streamAbort?.abort();booted=false;
  const response=await fetch('/api/session',{method:access?'POST':'GET',headers:access?{'Content-Type':'application/json',...authHeaders()}:{},credentials:'same-origin',...(access?{body:'{}'}:{})});
  if(generation!==startGeneration)return;
  if(response.status===401){showAccessRequired(Boolean(access));return;}
  if(!response.ok)throw new Error('浏览器连接失败，请刷新页面重试。');
  authorized=true;access=null;sessionStorage.removeItem('sessora-access');document.body.dataset.authorized='true';
  if(fragment.has('access'))history.replaceState(null,'',location.pathname+location.search);
  let summary=null,overview=null,bootError=null;
  try{summary=await rpc('ui.summary');}catch(error){bootError=error;}
  try{await loadGroups();}catch(error){bootError=error;}
  try{overview=await rpc('integration.overview',{});}catch{}
  if(generation!==startGeneration)return;
  if(summary)state.summary=summary;
  if(overview){state.overview=overview;state.overviewError=null;}
  paintReadyPill();
  void rpc('app.update.check',{cached_only:true}).then(paintUpdateIndicator).catch(()=>{});
  if(bootError)showBootError();
  // Unknown ?source=... or an oversized ?q= falls back cleanly instead of
  // filtering the catalog to nothing or round-tripping a huge string.
  const requestedSource=initialRoute.get('source')||'';
  state.source=knownSources.has(requestedSource)?requestedSource:'';
  state.q=Array.from(initialRoute.get('q')||'').slice(0,256).join('');
  const groupKey=initialRoute.get('group');
  if(groupKey)state.group=state.groups.find(group=>group.key===groupKey)||null;
  const requested=initialRoute.get('view')||'library';
  const focus=requested==='status'?'sources':undefined;
  await switchView(requested,{uid:initialRoute.get('uid'),native:initialRoute.get('native'),event:initialRoute.get('event'),reveal:initialRoute.has('uid'),focus});
  booted=true;
  void subscribe();
}
run(start);
