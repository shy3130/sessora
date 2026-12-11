// Settings: Agent policies, source sync, browser access, help and version.
import { state, rpc, run, node, icon, badge, chip, button, field, formSubmit, names, time, errorText, openDialog, copyText, setText, restoreFocus } from './core.js';

const readModes={strict:'安全只读',business_readonly:'只读索引'};
const jobStates={ok:'完成',running:'进行中',queued:'等待中',partial:'部分完成',error:'失败',cancelled:'已取消'};
const agentKinds=['antigravity','codex','dsh','zcode','claude','claude-code'];
const agentName=kind=>kind==='claude'?'Claude Desktop':names[kind]||kind;
const sourceLocations={
  codex:['~/.codex','选择包含 sessions 或 state_5.sqlite 的目录。'],
  dsh:['~/.dsh','选择包含 sessions 的目录。'],
  zcode:['~/.zcode','选择包含 cli 目录的上一级。'],
  claude:['~/.claude','选择 Claude Code 的资料目录，或 Claude Desktop 的应用支持目录。'],
  antigravity:['~/.gemini/antigravity','选择包含 brain 或 conversation_summaries.db 的目录。']
};
function formatBytes(bytes){
  const n=Number(bytes)||0;
  if(n<1024)return n+' B';
  if(n<1024*1024)return (n/1024).toFixed(1)+' KiB';
  if(n<1024*1024*1024)return (n/(1024*1024)).toFixed(1)+' MiB';
  return (n/(1024*1024*1024)).toFixed(2)+' GiB';
}

function healthState(source){
  if(source.collection_enabled===false)return {label:'已暂停收录',tone:''};
  if(source.scanning)return {label:'正在读取',tone:''};
  if(source.health==='ok'){
    return source.session_count===0?{label:'暂无本地会话',tone:''}:{label:'同步正常',tone:'ok'};
  }
  if(source.health==='degraded'){
    const error=source.last_error||'';
    if(/没有读取这个目录的权限|Permission denied|Operation not permitted|EACCES|EPERM/i.test(error))return {label:'读取权限不足',tone:'warn'};
    if(/找不到这个目录/.test(error))return {label:'目录未找到',tone:'warn'};
    if(/Unverified .* version|Unsupported .* (version|schema|generation|envelope)|schema is unsupported|no such table/i.test(error))return {label:'日志格式不支持',tone:'warn'};
    if(source.harness==='zcode'&&source.session_count===0&&/db\.sqlite/.test(error)&&/No such file or directory|ENOENT/i.test(error))return {label:'暂无本地会话',tone:''};
    return {label:'读取降级',tone:'warn'};
  }
  return {label:'等待检查',tone:''};
}
function jobDuration(job){
  if(!job.started_at||!job.finished_at)return '—';
  const started=Date.parse(job.started_at),finished=Date.parse(job.finished_at);
  if(!Number.isFinite(started)||!Number.isFinite(finished))return '—';
  const ms=Math.max(0,finished-started);
  return ms<1000?ms+' 毫秒':(ms/1000).toFixed(1)+' 秒';
}
function step(title,description){return node('li',{},node('strong',{},title),node('span',{},description));}
function shortcut(key,label){return node('li',{},node('kbd',{},key),node('span',{},label));}

// A browser-access link button; the cookie session established by the shell is enough.
function browserLinkButton(label='复制浏览器访问链接'){
  const text=node('span',{},label);
  const control=node('button',{class:'button',type:'button'},icon('link'),text);
  control.addEventListener('click',()=>run(async()=>{
    if(control.disabled)return;
    control.disabled=true;control.setAttribute('aria-busy','true');setText(text,'正在获取链接…');
    try{
      let response;
      try{
        response=await fetch('/api/browser-link',{method:'POST',headers:{'Content-Type':'application/json'},credentials:'same-origin',body:'{}',signal:AbortSignal.timeout(12000)});
      }catch{throw new Error('浏览器访问链接暂时没有取到，请稍后重试。');}
      if(!response.ok)throw new Error('浏览器访问链接暂时没有取到，请重新连接后重试。');
      const value=await response.json().catch(()=>null);
      if(!value?.url)throw new Error('浏览器访问链接暂时没有取到，请重新连接后重试。');
      await copyText(value.url,'已复制浏览器访问链接');
    }finally{
      if(control.isConnected){
        control.disabled=false;control.removeAttribute('aria-busy');setText(text,label);
        // Disabling the focused button drops focus to <body>; keep the keyboard user in place.
        if(!document.activeElement||document.activeElement===document.body)control.focus({preventScroll:true});
      }
    }
  }));
  return control;
}

function helpDialogContent(){
  const isMac=/Mac|iPhone|iPad/.test(navigator.platform||'');
  return node('div',{class:'help'},
    node('h3',{class:'help-heading'},'三步用法'),
    node('ol',{class:'help-steps'},
      step('翻记录','在「对话与续聊」查找会话。点击「复制前情」，可粘贴到新对话。'),
      step('连工具','切到「连接 AI 工具」，选好项目和常用的 AI（Antigravity、Codex、DSH、ZCode、Claude），点一下即完成只读接入。'),
      step('新窗口直接说','回到对应的 AI 工具新开对话，直接说出卡片里的提问示例，就能延续刚才或别的 AI 的进度。')),
    node('h3',{class:'help-heading'},'键盘快捷键'),
    node('ul',{class:'shortcut-list'},
      shortcut(isMac?'⌘ K':'Ctrl K','在任意页面搜索会话'),
      shortcut('↑ ↓','在会话或项目列表中移动'),
      shortcut('Enter','打开选中的会话或项目'),
      shortcut('Esc','关闭弹窗、收起选项、清空搜索或返回列表')),
    node('div',{class:'settings-actions'},browserLinkButton()),
    node('p',{class:'hint'},'浏览器访问链接相当于本机凭据，只在自己的浏览器打开。'));
}

export async function mountSettings(root,options={}){
  let disposed=false,refreshTimer=null,statusPending=false,statusLoaded=false,lastStatusAt=0,checkPending=false;
  const timers=new Set();
  const sourceRows=new Map();
  let agentSettings=null,agentPending=false,agentLoadPending=false;
  const agentControls=new Map();

  function later(action,delay){
    const timer=setTimeout(()=>{timers.delete(timer);if(!disposed)action();},delay);
    timers.add(timer);
    return timer;
  }
  function clearTimers(){
    for(const timer of timers)clearTimeout(timer);
    timers.clear();
    if(refreshTimer){clearTimeout(refreshTimer);refreshTimer=null;}
  }

  // ---------- Agent 设置 ----------
  const agentFeedback=node('p',{class:'agent-feedback',role:'status','aria-live':'polite'});
  const agentError=node('div',{class:'settings-error'});
  agentError.hidden=true;
  const agentList=node('div',{class:'agent-settings-list','aria-label':'各个 Agent 的全局设置'});
  const agentSection=node('section',{class:'settings-section','aria-labelledby':'agents-heading'},
    node('h2',{class:'settings-heading',id:'agents-heading'},'Agent 设置'),
    node('p',{class:'settings-lead',id:'agent-scope'},'对这台电脑的所有项目生效，修改后自动保存。关闭开关会保留已收录的会话和原客户端配置。'),
    node('dl',{class:'agent-settings-guide'},
      node('div',{},node('dt',{},'收录新会话'),node('dd',{},'将这个工具的新会话同步到 Sessora。')),
      node('div',{},node('dt',{},'读取共享历史'),node('dd',{},'允许这个工具查阅 Sessora 中的历史；仍需先连接工具。'))),
    node('div',{class:'agent-settings-head','aria-hidden':'true'},node('span',{},'AI 工具'),node('span',{},'收录新会话'),node('span',{},'读取共享历史')),
    agentList,agentFeedback,agentError,
    node('p',{class:'settings-lead'},'暂停读取后，已标记 Agent 身份的 Sessora 连接立即受控。旧手动 MCP 连接需用新版配置重新接入，才受对应开关控制。已送入 AI 对话的内容无法撤回；手动执行的 CLI 查询不受影响。'));

  for(const kind of agentKinds){
    const nameBadge=badge(kind);setText(nameBadge,agentName(kind));
    const sourceCount=node('p',{class:'agent-source-count'},'正在检查来源…');
    const controls={};
    const row=node('div',{class:'agent-setting-row','data-agent':kind},
      node('div',{class:'agent-setting-name'},nameBadge,sourceCount));
    for(const [key,label] of [['collect','收录新会话'],['share','读取共享历史']]){
      const value=node('span',{class:'agent-switch-value'},'读取中…');
      const control=button('',()=>saveAgent(kind,key),'agent-switch');
      control.setAttribute('role','switch');
      control.setAttribute('aria-label',agentName(kind)+' · '+label);
      control.setAttribute('aria-describedby','agent-scope');
      control.disabled=true;
      control.append(node('span',{class:'agent-switch-track','aria-hidden':'true'},node('span')),value);
      row.append(node('div',{class:'agent-setting-control'},node('span',{class:'agent-setting-label','aria-hidden':'true'},label),control));
      controls[key]={control,value};
    }
    agentControls.set(kind,{sourceCount,...controls});
    agentList.append(row);
  }

  function paintAgents(value){
    if(!value?.agents||!Number.isInteger(value.revision)||agentSettings&&value.revision<agentSettings.revision)return;
    agentSettings=value;
    for(const kind of agentKinds){
      const entry=agentControls.get(kind),policy=value.agents[kind];
      if(!policy)continue;
      const count=value.source_counts?.[kind]||0;
      setText(entry.sourceCount,count?'已发现 '+count+' 个日志目录':'尚未发现日志目录');
      for(const key of ['collect','share']){
        const {control,value:label}=entry[key];
        control.disabled=agentPending;
        control.setAttribute('aria-checked',String(policy[key]));
        setText(label,policy[key]?'已开启':'已暂停');
      }
    }
  }
  function showAgentError(error,preferredControl=null){
    const retry=button('重新读取设置',()=>loadAgents(preferredControl,true),'quiet');
    agentError.replaceChildren(node('p',{role:'alert'},errorText(error)),retry);
    agentError.hidden=false;
  }
  async function loadAgents(preferredControl=null,restore=false){
    if(agentLoadPending)return;
    agentLoadPending=true;
    const retry=agentError.querySelector('button');
    if(retry){retry.disabled=true;retry.setAttribute('aria-busy','true');setText(retry,'正在重新读取…');}
    try{
      const value=await rpc('agents.settings.get');
      if(disposed)return;
      paintAgents(value);agentError.hidden=true;agentError.replaceChildren();
      if(restore){
        const target=preferredControl?.isConnected&&!preferredControl.disabled?preferredControl:[...agentControls.values()].flatMap(entry=>[entry.collect.control,entry.share.control]).find(control=>!control.disabled);
        if(target)restoreFocus(target);
      }
    }catch(error){
      if(!disposed){showAgentError(error,preferredControl);if(restore)restoreFocus(agentError.querySelector('button'));}
    }finally{
      agentLoadPending=false;
      if(retry?.isConnected){retry.disabled=false;retry.removeAttribute('aria-busy');setText(retry,'重新读取设置');}
    }
  }
  async function saveAgent(kind,key){
    if(agentPending||!agentSettings)return;
    const enabled=!agentSettings.agents[kind][key],control=agentControls.get(kind)[key].control;
    agentPending=true;paintAgents(agentSettings);
    control.setAttribute('aria-busy','true');
    agentError.hidden=true;agentError.replaceChildren();
    setText(agentFeedback,key==='collect'&&!enabled?'正在暂停收录，等待当前读取结束…':'正在保存…');
    delete agentFeedback.dataset.state;
    try{
      const value=await rpc('agents.settings.set',{harness:kind,[key]:enabled,base_revision:agentSettings.revision});
      if(disposed)return;
      agentSettings=value;
      if(state.summary)state.summary.agent_settings=value;
      state.overview=null;
      window.dispatchEvent(new CustomEvent('sessora:clients-changed'));
      setText(agentFeedback,agentName(kind)+' 的'+(key==='collect'?'会话收录':'历史读取')+(enabled?'已开启':'已暂停')+'。');
      agentFeedback.dataset.state='ok';
      refresh();
    }catch(error){
      if(disposed)return;
      setText(agentFeedback,'');showAgentError(error,control);
      // A conflict or lost response must show the server's saved value.
      try{const value=await rpc('agents.settings.get');if(!disposed)paintAgents(value);}catch{/* keep the error and last confirmed value */}
    }finally{
      agentPending=false;
      if(!disposed){control.removeAttribute('aria-busy');if(agentSettings)paintAgents(agentSettings);restoreFocus(control);}
    }
  }

  // ---------- 来源与同步 ----------
  const sourcesHeading=node('h2',{class:'settings-heading',id:'sources-heading',tabindex:'-1'},'来源与同步');
  const watcherLine=node('p',{class:'settings-watcher',role:'status'},'正在读取监听方式…');
  const feedback=node('p',{class:'settings-feedback',role:'status','aria-live':'polite'});
  const checkLabel=node('span',{},'立即检查所有来源');
  const checkButton=node('button',{class:'button',type:'button'},icon('sync'),checkLabel);
  const discoverButton=node('button',{class:'button',type:'button'},'重新发现来源');
  const addSourceButton=node('button',{class:'button quiet',type:'button','aria-controls':'source-add-form','aria-expanded':'false'},'添加来源');
  const sourceTool=node('select',{name:'source-tool',required:''},
    ...Object.keys(sourceLocations).map(kind=>node('option',{value:kind},names[kind])));
  const sourcePath=node('input',{type:'text',name:'source-path',required:'',maxlength:'4096',spellcheck:'false',autocomplete:'off'});
  const pathField=field('日志目录',sourcePath,sourceLocations.codex[1]);
  const pathHint=pathField.querySelector('.hint');
  const sourceForm=node('form',{class:'form source-add-form',id:'source-add-form',hidden:''},
    node('div',{class:'source-add-fields'},field('工具',sourceTool),pathField),
    node('div',{class:'source-add-actions'},node('button',{class:'button primary',type:'submit'},'添加并检查')));
  function updateSourceExample(){
    const [example,hint]=sourceLocations[sourceTool.value];
    sourcePath.placeholder=example;setText(pathHint,hint);
  }
  sourceTool.addEventListener('change',updateSourceExample);
  updateSourceExample();
  function toggleSourceForm(open){
    sourceForm.hidden=!open;
    addSourceButton.setAttribute('aria-expanded',String(open));
    if(open)requestAnimationFrame(()=>{
      const active=document.activeElement;
      if(!disposed&&!sourceForm.hidden&&(active===addSourceButton||active===document.body))sourceTool.focus();
    });
  }
  addSourceButton.addEventListener('click',()=>toggleSourceForm(sourceForm.hidden));
  formSubmit(sourceForm,async()=>{
    const result=await rpc('sources.add',{harness:sourceTool.value,root_path:sourcePath.value.trim()});
    if(disposed)return;
    sourceForm.reset();updateSourceExample();toggleSourceForm(false);restoreFocus(addSourceButton);
    setFeedback(result.added.length?'来源已添加，读取结果见下方。':'这个目录已添加，已提交检查。','ok');
    refresh();
  });
  const sourceEmpty=node('p',{class:'source-empty'},'正在读取来源状态…');
  const sourceList=node('div',{class:'source-list'},sourceEmpty);
  const statusError=node('div',{class:'settings-error'});
  statusError.hidden=true;
  const jobsSummary=node('summary');
  const jobsBody=node('tbody');
  const jobsScroller=node('div',{class:'table-scroll',tabindex:'0',role:'region','aria-label':'最近同步任务，可横向滚动'},
    node('table',{class:'jobs-table'},
      node('caption',{class:'visually-hidden'},'最近同步任务'),
      node('thead',{},node('tr',{},
        node('th',{scope:'col'},'时间'),node('th',{scope:'col'},'来源'),node('th',{scope:'col'},'状态'),node('th',{scope:'col'},'耗时'))),
      jobsBody));
  const jobsFold=node('details',{class:'jobs-disclosure'},jobsSummary,jobsScroller);
  jobsFold.hidden=true;
  const sourcesSection=node('section',{class:'settings-section',id:'sources','aria-labelledby':'sources-heading'},
    sourcesHeading,
    node('p',{class:'settings-lead'},'Sessora 从这台电脑的日志目录收录会话。安装新的工具后，可以重新发现来源。'),
    watcherLine,
    node('div',{class:'settings-actions'},checkButton,discoverButton,addSourceButton),
    sourceForm,feedback,sourceList,statusError,jobsFold);

  function setFeedback(message,state=''){
    setText(feedback,message);
    if(state)feedback.dataset.state=state;else delete feedback.dataset.state;
  }
  function makeSourceRow(source){
    const state=node('span',{class:'chip'});
    const observed=node('span');
    const success=node('span');
    const mode=node('span');
    const count=node('span');
    const directory=node('p',{class:'source-directory'});
    const errorBody=node('p',{class:'source-error-text'});
    const errorFold=node('details',{class:'source-error'},node('summary',{},'查看异常详情'),errorBody);
    errorFold.hidden=true;
    const row=node('div',{class:'source-row'},
      node('div',{class:'source-head'},badge(source.harness),node('code',{class:'source-id',title:source.id},source.id),state),
      directory,
      node('div',{class:'source-meta'},count,observed,success,mode),
      errorFold);
    sourceRows.set(source.id,{row,state,observed,success,mode,count,directory,errorFold,errorBody});
  }
  function paintSource(source){
    const entry=sourceRows.get(source.id);if(!entry)return;
    const health=healthState(source);
    entry.state.className='chip'+(health.tone?' '+health.tone:'');
    setText(entry.state,health.label);
    entry.directory.hidden=!source.root_path;
    setText(entry.directory,source.root_path||'');
    entry.count.hidden=!(source.session_count>0);
    setText(entry.count,source.session_count>0?'已收录 '+source.session_count.toLocaleString()+' 段会话':'');
    setText(entry.observed,'最近检查 '+time(source.observed_at));
    entry.success.hidden=!source.last_success_at;
    if(source.last_success_at)setText(entry.success,'最近成功 '+time(source.last_success_at));
    setText(entry.mode,'读取方式 '+(readModes[source.read_mode]||'只读索引'));
    const detail=typeof source.last_error==='string'?source.last_error.trim():'';
    entry.errorFold.hidden=!detail;
    setText(entry.errorBody,detail);
    if(!detail)entry.errorFold.open=false;
  }
  function paintSources(sources){
    const ids=new Set(sources.map(source=>source.id));
    for(const [id,entry] of sourceRows)if(!ids.has(id)){entry.row.remove();sourceRows.delete(id);}
    for(const source of sources){if(!sourceRows.has(source.id))makeSourceRow(source);paintSource(source);}
    const rows=sources.map(source=>sourceRows.get(source.id).row);
    const current=[...sourceList.children].filter(child=>child!==sourceEmpty);
    if(current.length!==rows.length||current.some((child,index)=>child!==rows[index]))sourceList.replaceChildren(...rows);
    if(!sources.length){setText(sourceEmpty,'还没有历史来源。可以重新发现本机工具，或手动添加日志目录。');sourceList.append(sourceEmpty);}
  }
  function jobRow(job){
    const state=job.state||'';
    return node('tr',{},
      node('td',{},time(job.started_at)),
      node('td',{class:'job-source'},job.source_id||'全部来源'),
      node('td',{},node('span',{class:'job-state '+state},jobStates[state]||'状态未知')),
      node('td',{},jobDuration(job)));
  }
  function paintWatcher(watcher){
    if(!watcher){setText(watcherLine,'监听方式未知');return;}
    const base=watcher.mode==='watch'?'FSEvents 实时监听中（按需触发，60 秒低频对账）':'定时轮询对账中';
    const seen=watcher.last_event_at?' · 最近文件变动 '+time(watcher.last_event_at):'';
    setText(watcherLine,base+seen);
  }
  function paintStatus(status){
    if(status?.agent_settings)paintAgents(status.agent_settings);
    const sources=Array.isArray(status?.sources)?status.sources:[];
    const jobs=Array.isArray(status?.jobs)?status.jobs:[];
    paintWatcher(status?.watcher||state.summary?.watcher);
    // A live refresh can recover the panel before the retry click lands; in
    // that case the detached button also drops focus, so restore it here too.
    const recovering=!statusError.hidden||statusError.contains(document.activeElement);
    statusError.hidden=true;statusError.replaceChildren();
    paintSources(sources);
    const visible=jobs.slice(0,10);
    jobsFold.hidden=!visible.length;
    if(!visible.length)jobsFold.open=false;
    setText(jobsSummary,'最近同步任务（'+visible.length+'）');
    jobsBody.replaceChildren(...visible.map(jobRow));
    lastStatusAt=Date.now();
    if(!statusLoaded){statusLoaded=true;setFeedback('');}
    if(checkPending){checkPending=false;setFeedback('来源状态已更新','ok');}
    if(recovering){const active=document.activeElement;if(!active||active===document.body||!active.isConnected)document.getElementById('page-title')?.focus({preventScroll:true});}
  }
  function paintStatusError(error){
    statusLoaded=false;checkPending=false;
    sourceRows.clear();sourceList.replaceChildren();
    jobsFold.hidden=true;jobsFold.open=false;jobsBody.replaceChildren();
    setFeedback('');
    const message=node('p',{role:'alert'},errorText(error));
    const retry=node('button',{class:'button quiet',type:'button'},'重试读取状态');
    retry.addEventListener('click',()=>run(async()=>{
      if(retry.disabled)return;
      retry.disabled=true;retry.setAttribute('aria-busy','true');setText(retry,'正在重试…');
      try{await loadStatus();}
      finally{
        if(retry.isConnected){retry.disabled=false;retry.removeAttribute('aria-busy');setText(retry,'重试读取状态');}
        else document.getElementById('page-title')?.focus({preventScroll:true});
      }
    }));
    statusError.replaceChildren(message,retry);
    statusError.hidden=false;
  }
  async function loadStatus(){
    if(disposed||statusPending)return;
    statusPending=true;
    try{
      const status=await rpc('sync.status');
      if(!disposed)paintStatus(status);
    }catch(error){
      if(disposed)return;
      if(error.code==='UNAUTHORIZED')throw error;
      paintStatusError(error);
    }finally{statusPending=false;}
  }
  function scheduleStatus(delay){
    if(disposed)return;
    if(refreshTimer)clearTimeout(refreshTimer);
    refreshTimer=setTimeout(()=>{refreshTimer=null;if(!disposed)void run(()=>loadStatus());},Math.max(0,delay));
  }
  function refresh(){
    if(disposed)return;
    if(statusPending){scheduleStatus(250);return;}
    const wait=1200-(Date.now()-lastStatusAt);
    if(wait<=0)void run(()=>loadStatus());else scheduleStatus(wait);
  }
  const sourceSig=list=>(Array.isArray(list)?list:[]).map(s=>[s.id,s.health,s.collection_enabled,s.observed_at,s.last_success_at,s.last_error].join('|')).join(';');
  function onSummary(summary,previous){
    if(disposed)return;
    if(summary?.agent_settings)paintAgents(summary.agent_settings);
    if(summary?.watcher)paintWatcher(summary.watcher);
    if(summary?.runtime)paintRuntime(summary.runtime);
    if(!previous)return;
    if(sourceSig(previous.sources)!==sourceSig(summary?.sources))refresh();
  }

  discoverButton.addEventListener('click',()=>run(async()=>{
    if(discoverButton.disabled)return;
    discoverButton.disabled=true;discoverButton.setAttribute('aria-busy','true');setText(discoverButton,'正在查找来源…');
    setFeedback('');
    try{
      const result=await rpc('sources.discover');
      if(disposed)return;
      const added=result.added.length;
      setFeedback(added?'已添加 '+added+' 个来源，读取结果见下方。':result.sources.length?'已提交检查，读取结果见下方。':'没有发现本机来源，可以手动添加日志目录。',result.sources.length?'ok':'');
      refresh();
    }catch(error){
      if(!disposed)setFeedback(errorText(error),'error');
      if(error.code==='UNAUTHORIZED')throw error;
    }finally{
      if(!disposed){discoverButton.disabled=false;discoverButton.removeAttribute('aria-busy');setText(discoverButton,'重新发现来源');restoreFocus(discoverButton);}
    }
  }));

  checkButton.addEventListener('click',()=>run(async()=>{
    if(checkButton.disabled)return;
    const started=performance.now();
    checkButton.disabled=true;checkButton.setAttribute('aria-busy','true');setText(checkLabel,'正在请求检查…');
    setFeedback('');
    try{
      await rpc('ingest.refresh');
      if(!disposed){checkPending=true;setFeedback('已提交检查任务，正在等待状态更新…','ok');scheduleStatus(2200);}
    }catch(error){
      if(!disposed){checkPending=false;setFeedback(errorText(error),'error');}
      if(error.code==='UNAUTHORIZED')throw error;
    }finally{
      // Keep the busy state long enough to read instead of flashing for a frame.
      const remaining=Math.max(0,320-(performance.now()-started));
      if(remaining>0)await new Promise(resolve=>setTimeout(resolve,remaining));
      if(!disposed&&checkButton.isConnected){checkButton.disabled=false;checkButton.removeAttribute('aria-busy');setText(checkLabel,'立即检查所有来源');restoreFocus(checkButton);}
    }
  }));

  // ---------- 存储与索引维护 ----------
  let lastMetrics=null,metricsLoading=false,compacting=false;
  const storageSummary=node('p',{class:'storage-summary',role:'status'},'正在统计本机索引容量…');
  const storageStats=node('dl',{class:'storage-metrics'},node('p',{class:'hint'},'正在读取底层存储指标…'));
  const storageFeedback=node('p',{class:'storage-feedback',role:'status','aria-live':'polite'});
  const refreshMetricsBtn=button('刷新详细统计',()=>loadMetrics(),'quiet');
  const compactBtn=button('清理并压缩索引',()=>runCompact(),'primary storage-compact');
  const storageFold=node('details',{class:'storage-disclosure'},
    node('summary',{},'查看底层存储统计（主库 · 索引 · 页状态）'),
    storageStats,
    node('div',{class:'settings-actions'},refreshMetricsBtn));
  const storageSection=node('section',{class:'settings-section',id:'storage'},
    node('h2',{class:'settings-heading'},'记录存储与维护'),
    node('p',{class:'settings-lead'},'后台自动保存本机对话与全文索引；觉得占用空间偏大时，可随时一键整理回收。'),
    storageSummary,
    node('div',{class:'settings-actions'},compactBtn),
    storageFeedback,
    storageFold);

  function metricCell(label,value,detail=''){
    return node('div',{class:'storage-metric'},
      node('dt',{},label),
      node('dd',{},value),
      detail?node('span',{class:'storage-metric-sub'},detail):null);
  }
  function paintMetrics(m){
    lastMetrics=m;
    const total=(m.db_bytes||0)+(m.wal_bytes||0);
    setText(storageSummary,'当前已收录 '+m.native_sessions+' 段会话，索引共占用 '+formatBytes(total)+(m.excluded_sessions?'（含 '+m.excluded_sessions+' 段已排除共享）':'')+'。');
    storageStats.replaceChildren(
      metricCell('总占用（主库 + WAL）',formatBytes(total),'主库 '+formatBytes(m.db_bytes)+' · WAL '+formatBytes(m.wal_bytes)),
      metricCell('对话正文 vs 工具载荷',formatBytes(m.message_bytes)+' / '+formatBytes(m.tool_bytes),m.message_events+' 条对话 · 含非消息共计 '+m.active_events+' 条'),
      metricCell('全文索引（FTS5）',m.fts_chunks+' 段（'+formatBytes(m.fts_bytes)+'）','仅索引对话正文 · '+formatBytes(m.fts_chars)+' 字符'),
      metricCell('会话与页状态',m.native_sessions+' 段（排除 '+m.excluded_sessions+' 段）','空闲页 '+m.free_pages+' / '+m.page_count)
    );
  }
  async function loadMetrics(){
    if(disposed||metricsLoading)return;
    metricsLoading=true;refreshMetricsBtn.disabled=true;
    try{
      const m=await rpc('db.metrics');
      if(!disposed)paintMetrics(m);
    }catch(error){
      if(!disposed){
        if(error.code==='UNAUTHORIZED')throw error;
        storageStats.replaceChildren(node('p',{class:'hint'},errorText(error)));
      }
    }finally{
      metricsLoading=false;
      if(!disposed&&refreshMetricsBtn.isConnected)refreshMetricsBtn.disabled=compacting;
    }
  }
  async function runCompact(){
    if(disposed||compacting)return;
    compacting=true;compactBtn.disabled=true;refreshMetricsBtn.disabled=true;
    compactBtn.setAttribute('aria-busy','true');compactBtn.textContent='正在压缩…';
    setText(storageFeedback,'正在整理索引并回收空白页，这可能需要几秒…');
    delete storageFeedback.dataset.state;
    const before=lastMetrics?(lastMetrics.db_bytes||0)+(lastMetrics.wal_bytes||0):null;
    try{
      const res=await rpc('maintenance.cleanup',{apply:true,orphans:true,trim_fts:true,compact:true});
      const m=await rpc('db.metrics');
      if(disposed)return;
      paintMetrics(m);
      const after=(m.db_bytes||0)+(m.wal_bytes||0);
      const reclaimed=before!=null&&before>after?'（从 '+formatBytes(before)+' 降至 '+formatBytes(after)+'）':'（当前共 '+formatBytes(after)+'）';
      setText(storageFeedback,'已完成整理'+reclaimed+'：回收孤儿对象 '+res.unreferenced_objects+' 个，清理工具索引 '+res.trimmed_fts_chunks+' 条。');
      storageFeedback.dataset.state='ok';
    }catch(error){
      if(!disposed){
        setText(storageFeedback,errorText(error));
        storageFeedback.dataset.state='error';
      }
    }finally{
      compacting=false;
      if(!disposed&&compactBtn.isConnected){
        compactBtn.disabled=false;compactBtn.removeAttribute('aria-busy');compactBtn.textContent='清理并压缩索引';
        refreshMetricsBtn.disabled=false;
        restoreFocus(compactBtn);
      }
    }
  }

  // ---------- 浏览器访问 ----------
  const browserSection=node('section',{class:'settings-section'},
    node('h2',{class:'settings-heading'},'浏览器访问'),
    node('p',{class:'settings-lead'},'在另一个浏览器打开 Sessora 时，复制本机授权链接。'),
    node('div',{class:'settings-actions'},browserLinkButton()),
    node('p',{class:'hint'},'只在自己的浏览器打开。'));

  // ---------- 使用帮助 ----------
  const helpButton=button('打开使用帮助',()=>openDialog('使用帮助',helpDialogContent()));
  helpButton.prepend(icon('help'));
  const helpSection=node('section',{class:'settings-section'},
    node('h2',{class:'settings-heading'},'使用帮助'),
    node('p',{class:'settings-lead'},'三步快速上手「对话与续聊」和「连接 AI 工具」，查看常用快捷键。'),
    node('div',{class:'settings-actions'},helpButton));

  // ---------- 关于与运行时自检 ----------
  const DEFAULT_RELEASES_URL='https://github.com/shy3130/sessora/releases';
  let updateChecking=false;
  const aboutVersion=node('p',{class:'settings-version','aria-live':'polite'},'正在读取版本…');
  const updateChip=node('span',{class:'chip',hidden:''});
  const aboutRuntime=node('p',{class:'settings-runtime','aria-live':'polite'},'正在核对运行模式…');
  const updateFeedback=node('p',{class:'settings-update-feedback',role:'status','aria-live':'polite'});
  const updateButtonLabel=node('span',{},'检查更新');
  const updateButton=node('button',{class:'button',type:'button'},icon('sync'),updateButtonLabel);
  const downloadLabel=node('span',{},'前往下载新版本');
  const downloadLink=node('a',{class:'button primary',href:DEFAULT_RELEASES_URL,target:'_blank',rel:'noopener noreferrer',referrerpolicy:'no-referrer',hidden:''},icon('external'),downloadLabel);
  const releasesLink=node('a',{class:'button quiet',href:DEFAULT_RELEASES_URL,target:'_blank',rel:'noopener noreferrer',referrerpolicy:'no-referrer'},icon('external'),node('span',{},'打开发布页'));
  const aboutSection=node('section',{class:'settings-section',id:'about','aria-labelledby':'about-heading'},
    node('h2',{class:'settings-heading',id:'about-heading'},'关于与版本更新'),
    node('div',{class:'settings-version-row'},aboutVersion,updateChip),
    aboutRuntime,
    updateFeedback,
    node('div',{class:'settings-actions'},updateButton,downloadLink,releasesLink),
    node('p',{class:'settings-lead'},'数据只保存在这台电脑；Sessora 不调用模型、不发送任务。仅在你点击「检查更新」时联网查询 GitHub Releases。'));

  function safeReleaseHref(value){
    const raw=typeof value==='string'?value.trim():'';
    return raw===DEFAULT_RELEASES_URL||raw.startsWith(DEFAULT_RELEASES_URL+'/')?raw:DEFAULT_RELEASES_URL;
  }
  function paintUpdate(result){
    if(!result)return;
    const releasesHref=safeReleaseHref(result.releases_url);
    releasesLink.href=releasesHref;
    const checked=result.checked_at?'（最近检查 '+time(result.checked_at)+'）':'';
    if(result.has_update&&result.latest_version){
      updateChip.className='chip warn';
      setText(updateChip,'发现新版本 v'+result.latest_version);
      updateChip.hidden=false;
      downloadLink.href=safeReleaseHref(result.release_url);
      setText(downloadLabel,'前往下载 v'+result.latest_version);
      downloadLink.hidden=false;
      releasesLink.hidden=true;
      const published=result.published_at?'，发布于 '+time(result.published_at):'';
      setText(updateFeedback,'发现新版本 v'+result.latest_version+'（当前 v'+(result.current_version||'')+'）'+published+'。'+checked);
      updateFeedback.dataset.state='warn';
    }else if(result.status==='up_to_date'){
      updateChip.className='chip ok';
      setText(updateChip,'已是最新');
      updateChip.hidden=false;
      downloadLink.hidden=true;
      releasesLink.hidden=false;
      setText(updateFeedback,'当前已是最新版本（v'+(result.current_version||result.latest_version||'')+'）。'+checked);
      updateFeedback.dataset.state='ok';
    }else{
      updateChip.hidden=true;
      downloadLink.hidden=true;
      releasesLink.hidden=false;
      setText(updateFeedback,'');
      delete updateFeedback.dataset.state;
    }
    window.dispatchEvent(new CustomEvent('sessora:update-status',{detail:result}));
  }
  updateButton.addEventListener('click',()=>run(async()=>{
    if(updateChecking)return;
    const started=performance.now();
    updateChecking=true;
    updateButton.disabled=true;updateButton.setAttribute('aria-busy','true');
    setText(updateButtonLabel,'正在检查更新…');
    setText(updateFeedback,'正在查询 GitHub 最新版本…');
    delete updateFeedback.dataset.state;
    try{
      const result=await rpc('app.update.check',{force:true});
      if(!disposed)paintUpdate(result);
    }catch(error){
      if(!disposed){
        setText(updateFeedback,errorText(error));
        updateFeedback.dataset.state='error';
      }
      if(error.code==='UNAUTHORIZED')throw error;
    }finally{
      const remaining=Math.max(0,320-(performance.now()-started));
      if(remaining>0)await new Promise(resolve=>setTimeout(resolve,remaining));
      updateChecking=false;
      if(!disposed&&updateButton.isConnected){
        updateButton.disabled=false;updateButton.removeAttribute('aria-busy');
        setText(updateButtonLabel,'检查更新');
        restoreFocus(updateButton);
      }
    }
  }));

  function paintRuntime(runtime){
    if(!runtime){setText(aboutRuntime,'运行模式未知');delete aboutRuntime.dataset.state;return;}
    const label=runtime.standalone?'独立 Rust 进程运行中':'当前运行环境异常';
    setText(aboutRuntime,'PID '+runtime.pid+' · '+label+' · '+runtime.exec);
    if(!runtime.standalone)aboutRuntime.dataset.state='warn';else delete aboutRuntime.dataset.state;
  }
  async function loadInfo(){
    try{
      const [info,summary,cachedUpdate]=await Promise.all([
        rpc('info'),
        state.summary?.runtime?Promise.resolve(state.summary):rpc('ui.summary').catch(()=>null),
        rpc('app.update.check',{cached_only:true}).catch(()=>null),
      ]);
      if(disposed)return;
      const version=String(info?.version||'').trim();
      setText(aboutVersion,version?'版本 '+version:'版本未知');
      paintRuntime(summary?.runtime||state.summary?.runtime);
      if(summary?.watcher||state.summary?.watcher)paintWatcher(summary?.watcher||state.summary?.watcher);
      if(cachedUpdate)paintUpdate(cachedUpdate);
    }catch(error){
      if(disposed)return;
      if(error.code==='UNAUTHORIZED')throw error;
      setText(aboutVersion,'版本未知');
    }
  }

  function focusSources(){
    if(disposed||!sourcesSection.isConnected)return;
    sourcesSection.scrollIntoView({block:'start'});
    sourcesHeading.focus({preventScroll:true});
  }
  function destroy(){
    disposed=true;
    clearTimers();
    sourceRows.clear();
  }

  const page=node('div',{class:'settings-page'},agentSection,sourcesSection,storageSection,browserSection,helpSection,aboutSection);
  root.replaceChildren(page);
  try{await Promise.all([loadAgents(),loadStatus(),loadInfo(),loadMetrics()]);}
  catch(error){destroy();throw error;}
  if(options.focus==='sources')requestAnimationFrame(()=>{if(!disposed)later(focusSources,0);});
  return {refresh,onSummary,destroy,focusSources};
}
