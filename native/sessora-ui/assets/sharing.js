// Guided AI client wizard: connect local AI tools to project history safely,
// show plain-Chinese readiness and example prompts, and keep technical knobs tucked away.
import { state, names, harness, time, plainSnippet, rpc, run, navigate, syncRoute, node, icon, badge, button, linkButton, field, formSubmit, errorText, empty, retryPanel, copyText, loadGroups, statusDot, toast, projectLabel, isTemporaryProject, hasProjectDirectory, hiddenProjectKeys, isProjectHidden, setProjectHidden, restoreFocus } from './core.js';

const PROJECT_KINDS=['codex','dsh','zcode','claude'];
const AUTO_CONNECT_KINDS=['codex','dsh','zcode','claude','antigravity'];
const ALL_TOOLS=['antigravity','codex','dsh','zcode','claude','claude-code'];
const TEMP_KEY='sessora-show-temp-projects';
const HIDDEN_OPEN_KEY='sessora-show-hidden-projects';
const PHASE_LABELS={idle:'空闲',thinking:'思考中',editing:'编辑中',testing:'测试中',waiting:'等待中',done:'已结束',unknown:'在线'};

const TOOL_DESCRIPTIONS={
  antigravity:'通过官方插件目录挂载只读工具，不改账号和内置配置，不影响官方功能。',
  codex:'让 Codex 在这个项目新开会话时自动带入或检索你的其他 AI 历史记录。',
  dsh:'让 DSH 在本项目回答时可以读取你用其他 AI 整理好的背景与决定。',
  zcode:'在项目配置中添加只读历史服务，不影响原有模型设置和补全。',
  claude:'为 Claude Desktop 登记本项目的只读历史连接器。',
  'claude-code':'在项目根目录写入 .mcp.json（只读），让 Claude Code 按需查阅本机历史。'
};
const TOOL_READY_HINTS={
  antigravity:'插件已就绪。在 Antigravity 里新开对话，直接说出下面的话术就能调用。',
  codex:'配置已保存。切到 Codex 重新打开或新开对话并允许本服务即可使用。',
  dsh:'配置已保存。回到 DSH 新建对话即可按需读取本项目记录。',
  zcode:'配置已保存。在 ZCode 重载插件或新开该项目会话即可生效。',
  claude:'配置已保存。重启 Claude Desktop 并在连接器中确认开启即可。',
  'claude-code':'已生成配置。在项目里重开 Claude Code 并允许接入（建议把 .mcp.json 加入 .gitignore）。'
};

const addedProjects=new Map();

const clientSaved=(kind,item)=>!item?.paused&&Boolean(item?.installation?.configured)&&(kind!=='dsh'||item.enabled!==false);
const setChip=(element,label,tone)=>{element.className='chip'+(tone?' '+tone:'');element.textContent=label;};
const readFlag=key=>{try{return localStorage.getItem(key)==='true';}catch{return false;}};
const writeFlag=(key,value)=>{try{localStorage.setItem(key,String(value));}catch{/* optional */}};
const rootsOf=project=>{
  if(Array.isArray(project?.roots))return project.roots;
  try{const roots=JSON.parse(project?.allowed_roots_json||'[]');return Array.isArray(roots)?roots:[];}catch{return [];}
};

export async function mountSharing(root,options={}){
  const epoch=state.epoch;
  let destroyed=false;
  const live=()=>!destroyed&&state.epoch===epoch;
  let groups=[],available=[],selected=null;
  let latest=null,liveActivity=null,statusLoading=false,statusError=null;
  let previewState={projectId:null,loading:false,error:null,context:null,receipts:null};
  let overviewLoading=false,refreshing=false;
  let busy=false,stepKind=null;
  const toolBusy=new Set();
  const errors=new Map();
  let detailTick=0;
  let pageBuilt=false;
  let tempOpen=readFlag(TEMP_KEY);
  let hiddenOpen=readFlag(HIDDEN_OPEN_KEY);
  let query='';
  let copying=false;
  let side=null,elements={};
  const rowMap=new Map();
  const agentPaused=kind=>state.summary?.agent_settings?.agents?.[kind]?state.summary.agent_settings.agents[kind].share===false:latest?.clients?.[kind]?.paused===true;

  function notifyClientsChanged(){
    window.dispatchEvent(new CustomEvent('sessora:clients-changed'));
  }

  // ---------- data ----------
  function collect(){
    for(const [id] of addedProjects)if(state.groups.some(group=>group.project_id===id))addedProjects.delete(id);
    const listed=state.groups.filter(hasProjectDirectory);
    groups=[...[...addedProjects.values()],...listed.filter(group=>!addedProjects.has(group.project_id))];
    available=AUTO_CONNECT_KINDS.filter(kind=>!agentPaused(kind)&&state.groups.some(group=>Object.keys(group.harnesses||{}).some(key=>harness(key)===kind)));
    const hidden=hiddenProjectKeys();
    const previous=selected;
    selected=null;
    if(previous)selected=groups.find(group=>group.key===previous.key)||(previous.project_id?groups.find(group=>group.project_id===previous.project_id):null)||null;
    if(!selected){
      const wanted=options.group?groups.find(group=>group.key===options.group):null;
      const fromState=state.group?groups.find(group=>group.key===state.group.key):null;
      selected=wanted||(fromState&&!hidden.has(fromState.key)?fromState:null)||groups.find(group=>!hidden.has(group.key)&&!isTemporaryProject(group.path))||groups.find(group=>!hidden.has(group.key))||groups[0]||null;
    }
    return previous;
  }
  const signature=()=>groups.map(group=>group.key+':'+(group.count||0)+':'+Object.keys(group.harnesses||{}).map(kind=>kind+(group.harnesses[kind]||0)).join(',')).join('|');
  const overviewEntries=()=>Array.isArray(state.overview?.projects)?state.overview.projects:[];
  const overviewEntry=id=>overviewEntries().find(entry=>entry.project_id===id)||null;
  const globalAntigravitySaved=()=>!agentPaused('antigravity')&&Boolean(
    clientSaved('antigravity',latest?.clients?.antigravity)||
    overviewEntries().some(entry=>entry.clients?.antigravity?.saved)||
    state.overview?.antigravity?.configured
  );

  function connectedCountForOverview(group){
    if(!group?.project_id)return globalAntigravitySaved()?1:0;
    const entry=overviewEntry(group.project_id);
    if(!entry||entry.error)return null;
    return ALL_TOOLS.filter(kind=>!agentPaused(kind)&&(entry.clients?.[kind]?.saved||(kind==='antigravity'&&globalAntigravitySaved()))).length;
  }
  function connectedCountForDetail(){
    if(!latest)return null;
    return ALL_TOOLS.filter(kind=>!agentPaused(kind)&&(clientSaved(kind,latest.clients?.[kind])||(kind==='antigravity'&&globalAntigravitySaved()))).length;
  }
  function chipForCount(count,hasIssue=false){
    if(hasIssue)return ['有待重试','warn'];
    if(count===null)return ['待检查',''];
    if(!count)return ['待连接',''];
    return ['已连 '+count+' 个','ok'];
  }
  function projectChip(group){
    if(!group?.project_id)return globalAntigravitySaved()?['待登记项目','']:['待连接',''];
    if(!state.overview)return ['待检查',''];
    const count=connectedCountForOverview(group);
    return chipForCount(count);
  }
  function detailChip(){
    if(!selected)return ['待连接',''];
    if(failedKinds().length)return ['有待重试','warn'];
    if(!selected.project_id)return projectChip(selected);
    if(latest)return chipForCount(connectedCountForDetail());
    if(statusError)return ['状态未知',''];
    return projectChip(selected);
  }
  const complete=()=>Boolean(latest)&&available.length>0&&available.every(kind=>kind==='antigravity'?globalAntigravitySaved():clientSaved(kind,latest.clients?.[kind]));
  const failedKinds=()=>[...errors.keys()].filter(kind=>ALL_TOOLS.includes(kind));

  async function loadOverview(){
    if(overviewLoading)return;
    overviewLoading=true;
    try{
      const value=await rpc('integration.overview',{});
      if(!live())return;
      state.overview=value;state.overviewError=null;
      notifyClientsChanged();
    }catch(error){
      if(!live())return;
      state.overview=null;state.overviewError=error;
    }finally{
      overviewLoading=false;
      if(live())paintChips();
    }
  }

  async function loadDetail(resetErrors=true){
    const group=selected;
    if(!group){return;}
    const tick=++detailTick;
    latest=null;liveActivity=null;statusError=null;statusLoading=Boolean(group.project_id);
    if(resetErrors){errors.clear();previewState={projectId:group.project_id||null,loading:false,error:null,context:null,receipts:null};}
    if(live())paintDetail();
    if(!group.project_id){statusLoading=false;if(live())paintDetail();return;}
    try{
      const [value,act]=await Promise.all([
        rpc('integration.status',{project_id:group.project_id}),
        rpc('activity.list',{project_id:group.project_id,limit:20}).catch(()=>null)
      ]);
      if(tick!==detailTick||!live())return;
      latest=value;liveActivity=act;statusError=null;
    }catch(error){
      if(tick!==detailTick||!live())return;
      latest=null;liveActivity=null;statusError=error;
    }
    statusLoading=false;
    if(live()){paintDetail();paintChips();}
  }

  function rememberProject(project,rootPath){
    const roots=rootsOf(project),path=roots[0]||rootPath;
    const group={key:'project:'+project.id,project_id:project.id,name:project.name||path.split('/').filter(Boolean).at(-1)||'项目',path,roots,directories:roots,count:0,harnesses:{},updated_at:null};
    addedProjects.set(project.id,group);
    if(!groups.some(item=>item.key===group.key))groups=[group,...groups];
    return group;
  }

  async function ensureProject(group){
    if(!group)throw new Error('请先选择一个项目。');
    if(group.project_id)return group.project_id;
    if(!group.path)throw new Error('这个项目没有可登记的目录。');
    let project;
    try{project=await rpc('project.create',{root:group.path,name:group.name});}
    catch(error){
      if(error.code!=='PROJECT_EXISTS')throw error;
      project=await rpc('project.resolve',{cwd:group.path});
    }
    group.project_id=project.id;
    try{await loadGroups();}catch{/* optional refresh */}
    collect();
    selected=groups.find(item=>item.project_id===project.id)||group;
    state.group=selected;
    syncRoute();
    if(live()){paintRows();paintSelection();paintDetail();}
    return project.id;
  }

  async function addProject(input){
    const path=String(input.value||'').trim();
    if(!path)return;
    let project;
    try{project=await rpc('project.create',{root:path});}
    catch(error){
      if(error.code==='PROJECT_EXISTS')project=await rpc('project.resolve',{cwd:path});
      else if(['ENOENT','ENOTDIR','EACCES','EPERM'].includes(error.code))throw new Error('这个目录不存在或无法访问，请检查路径后再试。');
      else throw error;
    }
    if(!project)return;
    try{await loadGroups();}catch{/* local list retains new item */}
    if(!live())return;
    input.value='';query='';
    if(side?.add)side.add.open=false;
    rememberProject(project,path);
    collect();
    if(isProjectHidden(selected?.key))setProjectHidden(selected.key,false);
    renderAll();
    const next=groups.find(group=>group.project_id===project.id)||null;
    if(!next)return;
    await selectProject(next);
    rowMap.get(next.key)?.button.focus({preventScroll:true});
    void loadOverview();
  }

  async function reload(){
    try{await loadGroups();}catch(error){state.groupsError=error;}
    if(!live())return;
    collect();
    if(selected&&isTemporaryProject(selected.path))tempOpen=true;
    if(selected&&isProjectHidden(selected.key))hiddenOpen=true;
    renderAll();
    void loadOverview();
    if(pageBuilt&&selected)await loadDetail(true);
  }

  // ---------- selection ----------
  async function selectProject(group){
    if(!group||busy||toolBusy.size)return;
    selected=group;
    state.group=group;
    latest=null;liveActivity=null;statusError=null;
    previewState={projectId:group.project_id||null,loading:false,error:null,context:null,receipts:null};
    syncRoute();
    if(side?.temp&&isTemporaryProject(group.path)){tempOpen=true;side.temp.open=true;}
    if(side?.hidden&&isProjectHidden(group.key)){hiddenOpen=true;side.hidden.open=true;}
    paintSelection();
    rowMap.get(group.key)?.button.scrollIntoView({block:'nearest',inline:'nearest'});
    renderDetail();
    await loadDetail(true);
  }

  function openRecords(){
    if(!selected)return;
    state.group=selected;
    navigate('library',{group:selected.key});
  }

  function toggleHiddenCurrent(){
    if(!selected)return;
    const hide=!isProjectHidden(selected.key);
    const label=projectLabel(selected);
    setProjectHidden(selected.key,hide);
    toast(hide?'已隐藏「'+label+'」（数据仍保留，可在左侧下方恢复）':'已恢复显示「'+label+'」');
    if(hide){
      const hidden=hiddenProjectKeys();
      const fallback=groups.find(group=>!hidden.has(group.key)&&!isTemporaryProject(group.path))||groups.find(group=>!hidden.has(group.key))||null;
      if(fallback&&fallback.key!==selected.key){
        selected=fallback;state.group=fallback;
      }
    }
    paintRows();
    paintSelection();
    renderDetail();
    void loadDetail(false);
  }

  // ---------- connecting tools ----------
  async function connectClient(projectId,kind){
    if(kind==='dsh'){
      const policy=await rpc('project.sharing.get',{project_id:projectId});
      await rpc('integration.connect',{project_id:projectId,harness:'dsh',base_revision:policy.revision});
    }else{
      await rpc('integration.connect',{project_id:projectId,harness:kind});
    }
  }

  async function enableSingle(kind){
    if(busy||toolBusy.has(kind)||!selected)return;
    const tick=++detailTick;
    toolBusy.add(kind);
    errors.delete(kind);
    paintDetail();
    try{
      const projectId=await ensureProject(selected);
      if(tick!==detailTick||!live())return;
      await connectClient(projectId,kind);
      if(tick!==detailTick||!live())return;
      latest=await rpc('integration.status',{project_id:projectId});
      toast('已为 '+projectLabel(selected)+' 连接 '+(names[kind]||kind));
      await loadOverview();
    }catch(error){
      if(tick===detailTick&&live())errors.set(kind,errorText(error));
    }finally{
      toolBusy.delete(kind);
      if(tick===detailTick&&live())paintDetail();
    }
  }

  async function enable(kinds){
    if(busy||statusLoading||!selected)return;
    const tick=++detailTick;
    busy=true;stepKind=null;errors.clear();
    paintDetail();
    try{
      const projectId=await ensureProject(selected);
      if(tick!==detailTick||!live())return;
      latest=await rpc('integration.status',{project_id:projectId});
      if(tick!==detailTick||!live())return;
      const defaultTargets=available.filter(kind=>!agentPaused(kind)&&!clientSaved(kind,latest.clients?.[kind])&&!(kind==='antigravity'&&globalAntigravitySaved()));
      const targets=(kinds?kinds.slice():[...new Set(defaultTargets)]).filter(kind=>!agentPaused(kind));
      for(const kind of targets){
        if(tick!==detailTick||!live())return;
        if(clientSaved(kind,latest?.clients?.[kind])||(kind==='antigravity'&&globalAntigravitySaved()))continue;
        stepKind=kind;paintDetail();
        try{await connectClient(projectId,kind);}
        catch(error){errors.set(kind,errorText(error));paintDetail();}
      }
      stepKind=null;
      latest=await rpc('integration.status',{project_id:projectId});
      await loadOverview();
    }catch(error){
      if(tick===detailTick){if(!latest)statusError=error;errors.set('status',errorText(error));}
    }finally{
      busy=false;stepKind=null;
      if(tick===detailTick&&live()){paintDetail();restoreFocus(elements.primary);}
    }
  }

  async function recheck(){
    if(busy)return;
    errors.clear();
    try{await Promise.all([loadDetail(false),loadOverview()]);}
    finally{restoreFocus(elements.recheck);}
  }

  function primaryMode(){
    if(busy||statusLoading||toolBusy.size)return 'waiting';
    if(!latest&&statusError)return 'recheck';
    if(errors.size&&failedKinds().length)return 'retry';
    if(!available.length&&!globalAntigravitySaved())return 'empty';
    if(complete()||(available.length===0&&globalAntigravitySaved()))return 'read';
    return 'enable';
  }
  function primaryState(){
    const mode=primaryMode();
    if(mode==='waiting')return {mode,label:busy?'正在连接…':'正在检查…',disabled:true};
    if(mode==='recheck')return {mode,label:'重新检查',disabled:false};
    if(mode==='retry')return {mode,label:'重试未完成的连接',disabled:false};
    if(mode==='read')return {mode,label:'去看看对话记录',disabled:false};
    if(mode==='empty')return {mode,label:'一键连上常用工具',disabled:true};
    return {mode,label:'一键连上常用工具',disabled:false};
  }
  async function primaryAction(){
    const mode=primaryMode();
    if(mode==='read'){openRecords();return;}
    if(mode==='recheck'){await recheck();return;}
    if(mode==='retry'){await enable(failedKinds());return;}
    if(mode==='enable')await enable();
  }

  // ---------- prompt helpers ----------
  function clientUsageSample(kind){
    const name=projectLabel(selected);
    if(kind==='antigravity')return '帮我读一下 Sessora 里「'+name+'」的最近对话记录，接着往下做。';
    return '请先读取本项目「'+name+'」在 Sessora 里的最近会话记录，了解前情后接着往下做。';
  }
  function digestText(group,recent){
    const name=projectLabel(group),total=Number(group.count)||0;
    const counts=PROJECT_KINDS.map(kind=>[kind,group.harnesses?.[kind]!=null?Number(group.harnesses[kind]):recent.filter(item=>harness(item.harness)===kind).length]).filter(([,count])=>count>0);
    const counted=counts.map(([kind,count])=>names[kind]+' '+count+' 段').join('、');
    if(!total&&!recent.length)return '这是「'+name+'」项目。你可以读取本项目其他会话的进展，接着完成。';
    const scope=total?'已收录本项目 '+total+' 段会话'+(counted?'（'+counted+'）':''):'已收录'+counted;
    return '这是「'+name+'」项目，Sessora '+scope+'。你可以读取本项目其他会话的进展，接着完成。';
  }
  function setCopyFeedback(message,retry=false){
    if(!elements.copyFeedback)return;
    elements.copyFeedback.replaceChildren(node('span',{},message));
    if(retry)elements.copyFeedback.append(linkButton('重试复制',()=>copyPrompt()));
  }
  async function copyPrompt(){
    if(copying||!selected)return;
    copying=true;
    const group=selected;
    setCopyFeedback('正在整理前情摘要…');
    try{
      let recent=[];
      try{const page=await rpc('sessions.list',{directory_group:group.key,limit:8});recent=page.sessions||[];}
      catch{/* fallback cleanly */}
      const copied=await copyText(digestText(group,recent),'已复制项目前情提示');
      if(!live())return;
      if(copied)setCopyFeedback('已复制前情提示；粘贴给任意 AI 工具即可读取本项目进展。');
      else setCopyFeedback('复制未完成，请再点一次。',true);
    }finally{copying=false;}
  }

  // ---------- sidebar ----------
  function projectRow(group,showDirectory){
    const pressed=selected?.key===group.key;
    const name=projectLabel(group);
    const row=node('button',{type:'button',class:'sharing-project','aria-pressed':String(pressed),'data-project':group.key,title:group.path||name});
    row.disabled=busy;
    row.addEventListener('click',()=>run(()=>selectProject(group)));
    const chipEl=node('span',{class:'chip'});
    const parts=showDirectory&&group.path?group.path.split('/').filter(Boolean).slice(0,-1):[];
    row.append(
      node('span',{class:'sharing-project-name'},name),
      node('span',{class:'sharing-project-meta'},
        node('span',{},(Number(group.count)||0).toLocaleString()+' 段会话'),
        chipEl)
    );
    if(parts.length)row.append(node('span',{class:'sharing-project-path'},parts.slice(-2).join('/')));
    setChip(chipEl,...projectChip(group));
    rowMap.set(group.key,{button:row,chipEl,group});
    return node('li',{class:'sharing-project-item'},row);
  }

  function paintRows(){
    const focusKey=live()&&root.contains(document.activeElement)?document.activeElement?.dataset?.project||null:null;
    rowMap.clear();
    if(!side)return;
    const term=query.trim().toLocaleLowerCase();
    const hidden=hiddenProjectKeys();
    const match=group=>!term||(projectLabel(group)+' '+(group.path||'')).toLocaleLowerCase().includes(term);
    const names=new Map();
    for(const group of groups){
      const label=projectLabel(group);
      names.set(label,(names.get(label)||0)+1);
    }
    const row=group=>projectRow(group,names.get(projectLabel(group))>1);
    const normal=groups.filter(group=>!hidden.has(group.key)&&!isTemporaryProject(group.path)&&match(group));
    const temporary=groups.filter(group=>!hidden.has(group.key)&&isTemporaryProject(group.path)&&match(group));
    const hiddenList=groups.filter(group=>hidden.has(group.key)&&match(group));
    const totalTemp=groups.filter(group=>!hidden.has(group.key)&&isTemporaryProject(group.path)).length;
    const totalHidden=groups.filter(group=>hidden.has(group.key)).length;
    side.list.replaceChildren(...normal.map(row));
    side.tempRows.replaceChildren(...temporary.map(row));
    side.hiddenRows.replaceChildren(...hiddenList.map(row));
    side.noMatch.hidden=Boolean(normal.length||temporary.length||hiddenList.length||!groups.length);
    side.temp.hidden=!totalTemp;
    setText(side.tempCount,'临时与草稿目录（'+totalTemp+'）');
    side.temp.open=term?temporary.length>0:tempOpen;
    side.hidden.hidden=!totalHidden;
    setText(side.hiddenCount,'已隐藏目录（'+totalHidden+'）');
    side.hidden.open=term?hiddenList.length>0:hiddenOpen;
    paintChips();
    if(focusKey)rowMap.get(focusKey)?.button.focus({preventScroll:true});
  }
  function setText(element,value){if(element.textContent!==value)element.textContent=value;}
  function paintSelection(){
    for(const item of rowMap.values())item.button.setAttribute('aria-pressed',String(item.group.key===selected?.key));
  }
  function paintChips(){
    for(const item of rowMap.values()){
      const [label,tone]=projectChip(item.group);
      setChip(item.chipEl,label,tone);
    }
  }

  function moveProjectFocus(event){
    if(!['ArrowDown','ArrowUp','Home','End'].includes(event.key))return;
    if(!event.target?.matches?.('.sharing-project'))return;
    const rows=[...side.sidebar.querySelectorAll('.sharing-project')].filter(row=>!row.disabled&&!row.closest('details:not([open])'));
    const index=rows.indexOf(event.target);
    if(index<0)return;
    const next=event.key==='Home'?0:event.key==='End'?rows.length-1:index+(event.key==='ArrowDown'?1:-1);
    if(next<0||next>=rows.length)return;
    event.preventDefault();rows[next].focus({preventScroll:true});
  }

  function buildSidebar(){
    const search=node('input',{type:'search',class:'search-field',id:'project-search',name:'project-search',placeholder:'搜索项目','aria-label':'搜索项目',autocomplete:'off',maxlength:'200'});
    search.value=query;
    search.addEventListener('input',()=>{query=search.value;paintRows();});
    search.addEventListener('keydown',event=>{
      if(event.key==='Escape'&&search.value){event.preventDefault();search.value='';query='';paintRows();}
    });
    const list=node('ul',{class:'sharing-list','aria-label':'项目列表'});
    const noMatch=node('p',{class:'sharing-no-match',role:'status',hidden:''},'没有匹配的项目');
    const tempCount=node('span',{},'临时与草稿目录（0）');
    const tempRows=node('ul',{class:'sharing-fold-list','aria-label':'临时与草稿目录'});
    const temp=node('details',{class:'sharing-fold'},node('summary',{},tempCount),tempRows);
    temp.open=tempOpen;
    temp.addEventListener('toggle',event=>{if(!event.isTrusted)return;tempOpen=temp.open;writeFlag(TEMP_KEY,tempOpen);});

    const hiddenCount=node('span',{},'已隐藏目录（0）');
    const hiddenRows=node('ul',{class:'sharing-fold-list','aria-label':'已隐藏目录'});
    const hidden=node('details',{class:'sharing-hidden-fold'},node('summary',{},hiddenCount),hiddenRows);
    hidden.open=hiddenOpen;
    hidden.addEventListener('toggle',event=>{if(!event.isTrusted)return;hiddenOpen=hidden.open;writeFlag(HIDDEN_OPEN_KEY,hiddenOpen);});

    const add=node('details',{class:'sharing-add'},node('summary',{},'添加项目'),addProjectForm(true));
    add.addEventListener('toggle',()=>{if(add.open)add.querySelector('input[name="project-root"]')?.focus({preventScroll:true});});
    add.addEventListener('keydown',event=>{
      if(event.key!=='Escape'||!add.open||event.defaultPrevented)return;
      event.preventDefault();add.open=false;add.querySelector('summary')?.focus({preventScroll:true});
    });
    const sidebar=node('aside',{class:'sharing-sidebar','aria-label':'我的项目'},
      node('div',{class:'sharing-side-fixed'},node('h2',{class:'sharing-side-title'},'项目'),node('div',{class:'search-wrap sharing-search'},icon('search'),search)),
      list,noMatch,temp,hidden,add);
    sidebar.addEventListener('keydown',moveProjectFocus);
    side={sidebar,search,list,noMatch,temp,tempCount,tempRows,hidden,hiddenCount,hiddenRows,add};
    return sidebar;
  }

  function addProjectForm(withCancel=false){
    const input=node('input',{type:'text',name:'project-root',placeholder:'/Users/你/Project/仓库名',required:'',maxlength:'512'});
    const cancelBtn=withCancel?button('取消',()=>{if(side?.add){side.add.open=false;side.add.querySelector('summary')?.focus({preventScroll:true});}},'quiet'):null;
    const form=node('form',{class:'sharing-add-form'},
      field('项目完整路径',input,'输入或粘贴电脑里的项目文件夹路径，保存后会选中该项目。'),
      node('div',{class:'sharing-add-actions'},node('button',{type:'submit',class:'button primary'},'添加并选中'),cancelBtn));
    formSubmit(form,()=>addProject(input));
    return form;
  }

  // ---------- detail ----------
  async function loadPreview(){
    if(!selected?.project_id||previewState.loading)return;
    const projectId=selected.project_id,tick=detailTick;
    previewState={projectId,loading:true,error:null,context:null,receipts:null};
    paintPreview();
    try{
      const [ctx,receipts]=await Promise.all([
        rpc('project.context',{project_id:projectId,max_chars:2400}).catch(()=>null),
        rpc('sharing.receipts',{project_id:projectId,limit:15}).catch(()=>({receipts:[]}))
      ]);
      if(tick!==detailTick||!live())return;
      previewState={projectId,loading:false,error:null,context:ctx,receipts:receipts?.receipts||[]};
    }catch(error){
      if(tick!==detailTick||!live())return;
      previewState={projectId,loading:false,error:errorText(error),context:null,receipts:null};
    }
    if(live())paintPreview();
  }

  function renderDetail(){
    const detail=elements.detail;
    if(!detail||!selected)return;
    const chipEl=node('span',{class:'chip'});
    const hideBtn=button(isProjectHidden(selected.key)?'恢复显示':'隐藏此目录',()=>toggleHiddenCurrent(),'quiet');
    const recheckBtn=button('重新检查',()=>recheck(),'quiet sharing-recheck');
    const primaryBtn=button('一键连上常用工具',()=>primaryAction(),'primary sharing-primary');
    const copyDigestBtn=button('复制项目前情',()=>copyPrompt(),'quiet sharing-copy');
    const receipt=node('p',{class:'sharing-receipt',role:'status','aria-live':'polite'});
    const copyFeedback=node('p',{class:'sharing-copy-feedback',role:'status','aria-live':'polite'});
    const promptSample=node('code',{class:'sharing-usage-sample'},'请先读取 Sessora 里「'+projectLabel(selected)+'」的最近对话记录，接着往下做。');
    const promptCopyBtn=button('复制',()=>copyText(promptSample.textContent,'已复制提问示例，切到已连接的 AI 对话里发送即可'),'link-action');
    const promptBox=node('div',{class:'sharing-prompt-box',hidden:''},
      node('span',{class:'sharing-usage-tag'},'提问示例：'),
      promptSample,
      promptCopyBtn);
    const clientsList=node('div',{class:'sharing-clients-list',id:'sharing-clients-list'});
    const moreClients=node('details',{class:'sharing-more-clients'});
    const moreClientsList=node('div',{class:'sharing-clients-list'});
    const moreClientsSummary=node('summary',{},'更多支持的 AI 工具');
    moreClients.append(moreClientsSummary,moreClientsList);
    const liveRefresh=button('刷新窗口状态',()=>loadDetail(false),'quiet');
    const liveBody=node('div',{class:'sharing-live-body'});
    const previewBody=node('div',{class:'sharing-preview-body'});
    const advancedMeta=node('div',{class:'sharing-advanced-meta'});
    const advancedFold=node('details',{class:'sharing-advanced'},
      node('summary',{},'高级排查与单窗隔离（只读预览 · 在线窗口 · 临时关闭指令）'),
      node('div',{class:'sharing-advanced-inner'},
        node('div',{class:'sharing-clients-head'},node('h4',{},'正在运行的对话窗口'),liveRefresh),
        liveBody,
        node('div',{class:'sharing-preview-wrap'},node('div',{class:'sharing-clients-head'},node('h4',{},'共享预览与注入记录'),button('读取预览',()=>loadPreview(),'quiet')),previewBody),
        advancedMeta));
    advancedFold.addEventListener('toggle',()=>{
      if(advancedFold.open&&selected?.project_id&&!previewState.loading&&previewState.context===null)void loadPreview();
    });

    const summaryCard=node('section',{class:'sharing-wizard-hero'},
      node('div',{class:'sharing-actions'},primaryBtn,copyDigestBtn),
      receipt,
      copyFeedback,
      promptBox);

    const clientsSection=node('section',{class:'sharing-clients','aria-labelledby':'sharing-clients-heading'},
      node('div',{class:'sharing-clients-head'},
        node('h3',{id:'sharing-clients-heading'},'本机工具连接状态'),
        node('span',{class:'sharing-clients-sub'},'只读权限，不修改原有账号或内置设置')),
      clientsList,
      moreClients);

    const bodyWrap=node('div',{class:'sharing-detail-body'},
      node('header',{class:'sharing-detail-head'},
        node('div',{class:'sharing-detail-title'},
          node('h2',{class:'sharing-detail-name'},projectLabel(selected)),
          chipEl,
          node('div',{class:'sharing-head-tools'},hideBtn,recheckBtn)),
        node('p',{class:'sharing-detail-path',title:selected.path||''},selected.path||'当前尚未登记本地工作目录')),
      summaryCard,
      clientsSection,
      advancedFold);

    detail.replaceChildren(bodyWrap);

    elements={
      detail,chipEl,hideBtn,primary:primaryBtn,recheck:recheckBtn,copy:copyDigestBtn,
      receipt,copyFeedback,promptBox,clientsList,moreClients,moreClientsSummary,moreClientsList,
      liveRefresh,liveBody,previewBody,advancedFold,advancedMeta
    };
    paintDetail();
  }

  function toolCard(kind){
    const isAntigravity=kind==='antigravity';
    const paused=agentPaused(kind);
    const item=latest?.clients?.[kind]||null;
    const saved=clientSaved(kind,item)||(isAntigravity&&globalAntigravitySaved());
    const connected=saved&&item?.receiver?.status==='connected';
    const message=!saved&&!paused?errors.get(kind)||null:null;
    const pendingTool=busy&&stepKind===kind||toolBusy.has(kind);

    let dot='none',word='未连接';
    if(paused){word='已暂停读取';}
    else if(pendingTool){dot='pending';word='正在连接…';}
    else if(message){dot='error';word='需要重试';}
    else if(statusError&&!latest&&!isAntigravity){word='状态未知';}
    else if(connected){dot='connected';word=isAntigravity?'插件已就绪 · 已使用':'已接通 · 已使用';}
    else if(saved){dot='saved';word=isAntigravity?'插件已就绪':'已配置 · 等你使用';}

    const connectBtn=button(
      paused?'前往设置':pendingTool?'连接中…':saved?'重检 '+(names[kind]||kind):'连接 '+(names[kind]||kind),
      ()=>paused?navigate('settings'):isAntigravity?enableSingle('antigravity'):enableSingle(kind),
      saved||paused?'quiet sharing-client-btn':'sharing-client-btn');
    connectBtn.disabled=busy||pendingTool||statusLoading;

    const hintText=paused?'已在本机全局暂停此工具的历史读取。到「设置 → Agent 设置」重新开启后，可继续使用原连接。':message
      ? message
      : saved
        ? TOOL_READY_HINTS[kind]||'配置已保存，新开会话即可使用。'
        : TOOL_DESCRIPTIONS[kind]||'点击右侧按钮即可完成安全配置。';

    return node('section',{
      class:'sharing-client'+(isAntigravity?' is-global-tool':''),
      'data-client':kind,
      'data-state':message?'error':dot
    },
      node('div',{class:'sharing-client-top'},
        node('div',{class:'sharing-client-line'},badge(kind),statusDot(dot),node('span',{class:'sharing-client-word'},word)),
        connectBtn),
      node('p',{class:'sharing-client-hint'},hintText));
  }

  function paintClients(){
    if(!elements.clientsList)return;
    if(statusLoading&&!latest){
      elements.clientsList.replaceChildren(node('p',{class:'hint',role:'status'},'正在读取本机 AI 工具的连接状态…'));
      elements.moreClients.hidden=true;
      return;
    }
    for(const kind of [...errors.keys()])if(ALL_TOOLS.includes(kind)){
      if(kind==='antigravity'&&globalAntigravitySaved())errors.delete(kind);
      else if(kind!=='antigravity'&&latest&&clientSaved(kind,latest.clients?.[kind]))errors.delete(kind);
    }

    const activeSet=new Set(['antigravity',...available]);
    for(const kind of ALL_TOOLS){
      if(agentPaused(kind)||kind!=='antigravity'&&clientSaved(kind,latest?.clients?.[kind]))activeSet.add(kind);
    }
    const primaryTools=ALL_TOOLS.filter(kind=>activeSet.has(kind));
    const optionalTools=ALL_TOOLS.filter(kind=>!activeSet.has(kind));

    const headerNotice=statusError&&latest?[node('p',{class:'hint'},'本次实时检查暂时失败，下方展示的是上次记录。')]:[];
    elements.clientsList.replaceChildren(...headerNotice,...primaryTools.map(toolCard));

    if(optionalTools.length){
      elements.moreClients.hidden=false;
      setText(elements.moreClientsSummary,'其他可连接的 AI 工具（'+optionalTools.length+' 个：'+optionalTools.map(k=>names[k]||k).join('、')+'）');
      elements.moreClientsList.replaceChildren(...optionalTools.map(toolCard));
    }else{
      elements.moreClients.hidden=true;
      elements.moreClientsList.replaceChildren();
    }
  }

  function paintLiveActivity(){
    if(!elements.liveBody)return;
    if(elements.liveRefresh)elements.liveRefresh.disabled=busy||!selected?.project_id;
    const participants=Array.isArray(liveActivity?.participants)?liveActivity.participants:[];
    if(!selected?.project_id){
      elements.liveBody.replaceChildren(node('p',{class:'hint'},'登记项目后，可在这里看到正在打开该项目的对话窗口。'));
      return;
    }
    if(!participants.length){
      elements.liveBody.replaceChildren(node('p',{class:'hint'},'当前没有检测到处于活动中的协作窗口。'));
      return;
    }
    elements.liveBody.replaceChildren(node('ul',{class:'sharing-live-list'},...participants.map(p=>{
      const phase=p.stale?'待机':(PHASE_LABELS[p.phase||'unknown']||p.phase||'在线');
      const count=Array.isArray(p.paths)?p.paths.length:0;
      return node('li',{class:'sharing-live-item'},
        node('div',{class:'sharing-live-meta'},badge(p.harness),node('code',{class:'sharing-live-sid'},p.session_id),chip(phase,p.stale?'':'ok'),count?node('span',{class:'sharing-live-paths'},'涉及 '+count+' 处文件'):null),
        p.objective?node('p',{class:'sharing-live-objective'},p.objective):null);
    })));
  }

  function paintPreview(){
    if(!elements.previewBody||!elements.advancedFold)return;
    if(!selected?.project_id){
      elements.previewBody.replaceChildren(node('p',{class:'hint'},'完成任一工具连接后，可在此查看跨端读取记录。'));
      return;
    }
    if(!elements.advancedFold.open)return;
    if(previewState.loading){
      elements.previewBody.replaceChildren(node('p',{class:'hint',role:'status'},'正在读取共享内容预览…'));
      return;
    }
    if(previewState.error){
      elements.previewBody.replaceChildren(node('p',{class:'hint'},previewState.error),button('重试读取',()=>loadPreview(),'quiet'));
      return;
    }
    const receipts=previewState.receipts||[];
    const recent=previewState.context?.recent||[];
    const receiptsNode=node('div',{class:'sharing-preview-block'},
      node('h5',{},'最近跨端读取记录'),
      receipts.length
        ? node('ul',{class:'sharing-receipt-list'},...receipts.map(r=>node('li',{class:'sharing-receipt-item'},
            badge(r.harness),
            node('span',{},(r.chars_sent||0)+' 字符'),
            node('code',{class:'sharing-live-sid'},r.session_id),
            node('span',{class:'sharing-receipt-time'},time(r.created_at)))))
        : node('p',{class:'hint'},'还没有 AI 工具读取过本项目的共享记录。'));
    const contextNode=node('div',{class:'sharing-preview-block'},
      node('h5',{},'将提供给其他 AI 的近期摘要（已剔除手动排除的对话）'),
      recent.length
        ? node('ul',{class:'sharing-context-list'},...recent.slice(0,6).map(ev=>node('li',{class:'sharing-context-item'},
            node('div',{class:'sharing-live-meta'},badge(ev.harness),node('span',{},ev.kind==='message.user'?'用户提问':'AI 回答')),
            node('p',{class:'sharing-client-hint'},plainSnippet(ev.text||'').slice(0,160)||'（空内容）'))))
        : node('p',{class:'hint'},'当前项目还没有可提供的近期对话摘要。'));
    elements.previewBody.replaceChildren(receiptsNode,contextNode);
  }

  function paintAdvancedMeta(){
    if(!elements.advancedMeta)return;
    const locations=[];
    for(const kind of ALL_TOOLS){
      const loc=latest?.clients?.[kind]?.installation?.location;
      if(loc)locations.push((names[kind]||kind)+'：'+loc);
    }
    elements.advancedMeta.replaceChildren(
      node('div',{class:'sharing-preview-block'},
        node('h5',{},'单个终端临时停用'),
        node('p',{class:'hint'},'如果某个命令行窗口不想读取或记录本机历史，只需在该窗口启动前执行或设置一次：'),
        node('div',{class:'sharing-command-row'},
          node('code',{class:'sharing-command'},'SESSORA_OFF=1'),
          button('复制环境变量',()=>copyText('SESSORA_OFF=1','已复制隔离启动命令：SESSORA_OFF=1'),'quiet sharing-iso-copy'))),
      locations.length
        ? node('div',{class:'sharing-preview-block'},
            node('h5',{},'已写入的本机配置位置'),
            node('ul',{class:'sharing-location-list'},...locations.map(line=>node('li',{},node('code',{},line)))))
        : null);
  }

  function paintDetail(){
    if(!elements.detail||!elements.primary||!selected)return;
    const [chipLabel,chipToneName]=detailChip();
    setChip(elements.chipEl,chipLabel,chipToneName);
    if(elements.hideBtn)elements.hideBtn.textContent=isProjectHidden(selected.key)?'恢复显示':'隐藏此目录';
    const primary=primaryState();
    elements.primary.textContent=primary.label;
    elements.primary.disabled=primary.disabled;
    elements.primary.setAttribute('aria-busy',String(busy));
    elements.copy.disabled=busy||copying;
    elements.recheck.disabled=busy||statusLoading;
    elements.receipt.textContent=receiptText();
    elements.receipt.dataset.state=receiptTone();
    if(elements.promptBox){
      const ready=connectedCountForDetail();
      elements.promptBox.hidden=!(ready&&ready>0);
    }
    for(const item of rowMap.values())item.button.disabled=busy||toolBusy.size>0;
    paintClients();
    paintLiveActivity();
    paintPreview();
    paintAdvancedMeta();
    paintChips();
  }

  function receiptText(){
    if(!selected)return '';
    if(busy)return stepKind?'正在为 '+(names[stepKind]||stepKind)+' 写入只读连接配置…':'正在连接常用 AI 工具…';
    if(statusLoading)return '正在检查各 AI 工具的连接状态…';
    if(statusError)return errorText(statusError);
    if(failedKinds().length)return '有工具连接未完成，请展开对应卡片查看原因或点「重试未完成的连接」。';
    if(errors.has('status'))return errors.get('status');
    if(!available.length&&!globalAntigravitySaved())return '尚未检测到正在使用的项目工具；可先点击下方「连接 Antigravity」，或在本机打开 Codex / DSH / ZCode / Claude 后点「重新检查」。';
    const ready=connectedCountForDetail();
    if(ready&&ready>0)return '已连接 '+ready+' 个工具。在上方工具里新开对话并复制示例话术就能开始续接前情。';
    return '点击上方按钮一次连好，也可以只点下面某一个你常用的 AI 工具单独连接。';
  }
  function receiptTone(){
    if(busy)return 'pending';
    if(statusError||failedKinds().length)return 'error';
    if(!available.length&&!globalAntigravitySaved())return '尚未检测到正在使用的项目工具；可先点击下方「连接 Antigravity」，或在本机打开 Codex / DSH / ZCode / Claude 后点「重新检查」。';
    const ready=connectedCountForDetail();
    if(ready&&ready>0)return 'success';
    return '';
  }

  // ---------- layouts ----------
  function renderPage(){
    pageBuilt=true;
    rowMap.clear();
    const detail=node('div',{class:'sharing-detail',id:'sharing-detail'});
    const page=node('div',{class:'sharing-page'},buildSidebar(),detail);
    root.replaceChildren(page);
    elements={detail};
    paintRows();paintSelection();renderDetail();
  }
  function renderEmpty(){
    pageBuilt=false;rowMap.clear();side=null;elements={};
    const page=node('div',{class:'sharing-page sharing-page-single'},
      node('div',{class:'sharing-empty'},empty('先选择一个项目目录','只要本机用过任意 AI 工具，项目会自动出现在这里；也可以手动登记新目录。',addProjectForm())));
    root.replaceChildren(page);
  }
  function renderError(){
    pageBuilt=false;rowMap.clear();side=null;elements={};
    const page=node('div',{class:'sharing-page sharing-page-single'},retryPanel('项目列表暂时没有读到',state.groupsError,reload));
    root.replaceChildren(page);
  }
  function renderAll(){
    if(!live())return;
    if(state.groupsError&&!groups.length){renderError();return;}
    if(!groups.length){renderEmpty();return;}
    renderPage();
  }

  // ---------- lifecycle ----------
  if(!state.groupsLoaded){try{await loadGroups();}catch{/* renderAll shows failure */}}
  collect();
  if(selected&&isTemporaryProject(selected.path))tempOpen=true;
  if(selected&&isProjectHidden(selected.key))hiddenOpen=true;
  renderAll();
  if(pageBuilt){
    await Promise.all([selected?loadDetail(true):Promise.resolve(),loadOverview()]);
  }

  async function refresh(){
    if(destroyed||refreshing||busy||state.epoch!==epoch)return;
    refreshing=true;
    try{
      const before=signature(),selectedKey=selected?.key;
      collect();
      if(!live())return;
      if(!groups.length||!pageBuilt){
        renderAll();
      }else{
        if(signature()!==before)paintRows();
        paintSelection();
        if(selected?.key!==selectedKey){latest=null;statusError=null;renderDetail();}
      }
      if(!pageBuilt)return;
      await Promise.all([selected?loadDetail(false):Promise.resolve(),loadOverview()]);
    }finally{refreshing=false;}
  }

  return {
    refresh,
    onSummary(summary,previous){
      if(summary?.agent_settings?.revision!==previous?.agent_settings?.revision)void refresh();
    },
    destroy(){destroyed=true;detailTick++;rowMap.clear();side=null;elements={};}
  };
}
