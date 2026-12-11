// Session library: filters, the session catalog and the read-only reader.
import { markdown, renderMarkdown } from './markdown.js';
import { state, names, harness, sourceMark, time, timeFormat, dayLabel, lowSignal, snippetParts, rpc, run, navigate, syncRoute, node, icon, badge, button, toast, openDialog, closeDialog, field, formSubmit, errorText, empty, retryPanel, copyText, setText, loadGroups, projectLabel, chip, isTemporaryProject, hiddenProjectKeys, isProjectHidden, setProjectHidden, restoreFocus } from './core.js';

const $=id=>document.getElementById(id);
const narrowWorkspace=matchMedia('(max-width: 700px)');
let showTools=localStorage.getItem('sessora-show-tools')==='true';
let searchMessagesOnly=localStorage.getItem('sessora-search-messages-only')!=='false';
let promptsOnly=false;
let deferredSessionId=null;
let currentOptions=null;
let scrimSync=null;
let pendingFocusEventId=null;
let forceScrollBottom=false;

const sourceNames=names;
const rowTimeFormat=new Intl.DateTimeFormat('zh-CN',{hour:'2-digit',minute:'2-digit',hourCycle:'h23'});
const historyKinds={['message.user']:'用户消息',['message.assistant']:'Agent 回复','tool.call':'工具调用','tool.result':'工具结果','file.change':'文件变更'};
const groupByKey=key=>state.groups.find(group=>group.key===key)||null;
const sessionProjectName=item=>groupByKey(item.directory_group)?.name||item.cwd?.split('/').filter(Boolean).at(-1);

function sessionUrl(item,eventId){
  const params=new URLSearchParams();
  params.set('view','library');
  if(!eventId&&state.group)params.set('group',state.group.key);
  params.set('uid',item.id);
  if(item.native_id)params.set('native',item.native_id);
  if(eventId)params.set('event',eventId);
  return location.pathname+'?'+params.toString();
}
async function copyConversationLink(item,eventId){
  await copyText(new URL(sessionUrl(item,eventId),location.origin).href,eventId?'已复制消息链接':'已复制会话定位链接');
}

const clamped=(value,limit)=>{const points=Array.from(String(value||''));return points.slice(0,limit).join('')+(points.length>limit?'…':'');};
function setPageTitleForSelection(item){
  const project=item?sessionProjectName(item):null;
  // Keep the window/tab title short enough to be read and to stay stable.
  document.title=(item?.title?clamped(item.title,42)+' · ':'')+(project?clamped(project,24)+' · ':'')+'Sessora';
}

// ---------- filters ----------
function projectFilter(){
  const picker=node('select',{id:'home-project',name:'project','aria-label':'按项目筛选'});
  picker.addEventListener('change',()=>{
    state.group=picker.value?groupByKey(picker.value):null;
    if(!picker.value)localStorage.removeItem('sessora-last-project');else localStorage.setItem('sessora-last-project',picker.value);
    run(reloadLibrary);
  });
  return node('div',{class:'filter-field'},node('label',{for:'home-project'},'项目'),node('div',{class:'select-shell'},picker,icon('chevron')));
}
function paintProjectFilter(){
  const picker=document.querySelector('#home-project');if(!picker)return;
  const hidden=hiddenProjectKeys();
  const visible=state.groups.filter(group=>!hidden.has(group.key)||state.group?.key===group.key);
  const normal=visible.filter(group=>!isTemporaryProject(group.path));
  const temporary=visible.filter(group=>isTemporaryProject(group.path));
  const duplicate=new Map();for(const group of visible)duplicate.set(group.name,(duplicate.get(group.name)||0)+1);
  const toOption=group=>node('option',{value:group.key},projectLabel(group)+(duplicate.get(group.name)>1&&group.path?' · '+group.path:''));
  const children=[node('option',{value:''},'全部项目'),...normal.map(toOption)];
  if(temporary.length)children.push(node('optgroup',{label:'临时与草稿目录 ('+temporary.length+')'},...temporary.map(toOption)));
  picker.replaceChildren(...children);
  picker.value=state.group?.key||'';
  paintProjectActions();
}
function openHiddenProjectsDialog(){
  const list=node('div',{class:'hidden-projects-list'});
  const paint=()=>{
    const hidden=hiddenProjectKeys();
    const rows=state.groups.filter(group=>hidden.has(group.key));
    if(!rows.length){
      list.replaceChildren(node('p',{class:'hint'},'当前没有已隐藏的项目目录。'));
      return;
    }
    list.replaceChildren(...rows.map(group=>node('div',{class:'hidden-project-row'},
      node('div',{class:'hidden-project-meta'},node('strong',{},projectLabel(group)),node('span',{class:'hint'},group.path||'')),
      button('恢复显示',()=>{
        setProjectHidden(group.key,false);
        paintProjectFilter();
        paint();
        toast('已恢复显示「'+projectLabel(group)+'」');
      },'quiet'))));
  };
  paint();
  openDialog('已隐藏的项目目录',node('div',{class:'hidden-projects-dialog'},
    node('p',{class:'hint'},'隐藏只会把大目录或干扰项从项目筛选栏收起，不会删除任何已收录的会话记录。'),
    list,
    node('div',{class:'settings-actions'},button('完成',()=>closeDialog(),'primary'))));
}
function paintProjectActions(){
  const bar=document.querySelector('.catalog-filter-actions');if(!bar)return;
  const hidden=hiddenProjectKeys();
  const hiddenCount=state.groups.filter(group=>hidden.has(group.key)).length;
  const controls=[];
  if(state.group&&!hidden.has(state.group.key)){
    controls.push(button('隐藏此目录',()=>{
      const label=projectLabel(state.group);
      setProjectHidden(state.group.key,true);
      state.group=null;localStorage.removeItem('sessora-last-project');
      toast('已隐藏「'+label+'」（可在筛选旁恢复）');
      run(reloadLibrary);
    },'link-action filter-manage-btn'));
  }else if(state.group&&hidden.has(state.group.key)){
    controls.push(button('取消隐藏',()=>{
      const label=projectLabel(state.group);
      setProjectHidden(state.group.key,false);
      paintProjectFilter();
      toast('已恢复显示「'+label+'」');
    },'link-action filter-manage-btn'));
  }
  if(hiddenCount>0){
    controls.push(button('已隐藏 '+hiddenCount+' 个目录',openHiddenProjectsDialog,'link-action filter-manage-btn'));
  }
  bar.replaceChildren(...controls);
  bar.hidden=!controls.length;
}

function sourcePicker(){
  const label=node('span',{class:'source-picker-label'}),count=node('span',{class:'source-picker-count'});
  const trigger=node('button',{id:'home-source',type:'button',class:'source-picker-trigger',popovertarget:'source-menu','aria-controls':'source-menu','aria-expanded':'false'},label,count,icon('chevron'));
  const search=node('input',{type:'search',class:'source-picker-search',placeholder:'搜索来源','aria-label':'搜索来源',role:'combobox','aria-autocomplete':'list','aria-controls':'source-options','aria-expanded':'true',autocomplete:'off',maxlength:'80'});
  const list=node('div',{id:'source-options',class:'source-picker-options',role:'listbox','aria-label':'会话来源'});
  const noResults=node('p',{class:'source-picker-empty',role:'status',hidden:''},'没有匹配的来源');
  const menu=node('div',{id:'source-menu',class:'source-picker-menu',popover:'auto','aria-label':'会话来源'},
    node('div',{class:'source-picker-heading'},node('strong',{},'会话来源'),node('span',{class:'source-picker-scope'})),
    node('div',{class:'search-wrap'},icon('search'),search),list,noResults);
  const picker=node('div',{class:'filter-field source-picker'},node('label',{for:'home-source'},'来源'),trigger,menu);
  let activeKind='',options=[];
  function activate(kind){
    activeKind=kind;const active=options.find(option=>option.dataset.source===kind);
    for(const option of options)option.classList.toggle('highlighted',option===active);
    if(active){search.setAttribute('aria-activedescendant',active.id);active.scrollIntoView({block:'nearest'});}
    else search.removeAttribute('aria-activedescendant');
  }
  function choose(kind){
    menu.hidePopover();trigger.focus({preventScroll:true});
    if(state.source===kind)return;
    state.source=kind;run(reloadLibrary);
  }
  picker.update=(force=false)=>{
    const groups=state.group?[state.group]:state.groups,counts={};
    for(const group of groups)for(const [kind,total]of Object.entries(group.harnesses||{}))counts[kind]=(counts[kind]||0)+total;
    const total=groups.reduce((sum,group)=>sum+group.count,0),selectedCount=state.source?(counts[state.source]||0):total;
    setText(label,sourceNames[state.source]||'全部来源');setText(count,selectedCount.toLocaleString());
    trigger.classList.toggle('filtered',Boolean(state.source));
    trigger.setAttribute('aria-label','按来源筛选，'+(sourceNames[state.source]||'全部来源')+'，'+selectedCount.toLocaleString()+' 段会话');
    setText(menu.querySelector('.source-picker-scope'),state.group?.name||'全部项目');
    if(!force&&!menu.matches(':popover-open'))return;
    const query=search.value.trim().toLocaleLowerCase();
    const kinds=['',...Object.keys(sourceNames)].filter(kind=>!query||(sourceNames[kind]||'全部来源').toLocaleLowerCase().includes(query));
    options=kinds.map(kind=>node('button',{type:'button',id:'source-option-'+(kind||'all'),class:'source-picker-option',role:'option',tabindex:'-1','aria-selected':String(state.source===kind),'data-source':kind,onClick:()=>choose(kind)},
      kind?node('span',{class:'source-initial '+kind,'aria-hidden':'true'},sourceMark(kind)):icon('filter'),
      node('span',{class:'source-picker-option-label'},sourceNames[kind]||'全部来源'),node('span',{class:'source-picker-option-count'},(kind?(counts[kind]||0):total).toLocaleString()),
      state.source===kind?icon('check'):null));
    list.replaceChildren(...options);noResults.hidden=Boolean(options.length);
    activate(kinds.includes(activeKind)?activeKind:kinds.includes(state.source)?state.source:kinds[0]);
  };
  search.addEventListener('input',()=>{activeKind=undefined;picker.update();});
  search.addEventListener('keydown',event=>{
    if(event.isComposing)return;
    if(['ArrowDown','ArrowUp'].includes(event.key)){
      event.preventDefault();const index=options.findIndex(option=>option.dataset.source===activeKind);
      const next=Math.max(0,Math.min(options.length-1,index+(event.key==='ArrowDown'?1:-1)));
      if(options[next])activate(options[next].dataset.source);
    }else if(event.key==='Enter'){event.preventDefault();if(options.some(option=>option.dataset.source===activeKind))choose(activeKind);}
    else if(event.key==='Escape'){event.preventDefault();menu.hidePopover();trigger.focus({preventScroll:true});}
  });
  trigger.addEventListener('keydown',event=>{if(['ArrowDown','ArrowUp'].includes(event.key)){event.preventDefault();menu.showPopover();}});
  menu.addEventListener('beforetoggle',event=>{
    if(event.newState!=='open')return;
    search.value='';activeKind=state.source;picker.update(true);
    const bounds=trigger.getBoundingClientRect(),width=Math.min(300,innerWidth-24);
    menu.style.width=width+'px';menu.style.left=Math.max(12,Math.min(bounds.right-width,innerWidth-width-12))+'px';menu.style.top=(bounds.bottom+6)+'px';
    menu.style.maxHeight=Math.max(0,innerHeight-bounds.bottom-18)+'px';
  });
  menu.addEventListener('toggle',event=>{
    const open=event.newState==='open';trigger.setAttribute('aria-expanded',String(open));
    if(open){search.focus({preventScroll:true});activate(activeKind);}
  });
  menu.addEventListener('focusout',event=>{if(event.relatedTarget!==trigger&&!menu.contains(event.relatedTarget)&&menu.matches(':popover-open'))menu.hidePopover();});
  picker.update();return picker;
}

function searchField(){
  const search=node('input',{id:'session-search',class:'search-field',type:'search',placeholder:'搜索标题或正文',value:state.q,'aria-label':'查找会话','aria-keyshortcuts':'Meta+K Control+K',name:'session-search',autocomplete:'off',maxlength:'256'});
  const schedule=()=>{state.q=search.value;clearTimeout(search.timer);search.timer=setTimeout(()=>run(reloadLibrary),260);};
  const clear=node('button',{type:'button',class:'search-clear',hidden:'','aria-label':'清空搜索',title:'清空搜索'},icon('close'));
  const sync=()=>{const has=Boolean(search.value);kbd.hidden=has;clear.hidden=!has;wrap.classList.toggle('has-value',has);};
  const kbd=node('kbd',{'aria-hidden':'true'},/Mac|iPhone|iPad/.test(navigator.platform)?'⌘ K':'Ctrl K');
  const wrap=node('div',{class:'search-wrap'},icon('search'),search,kbd,clear);
  clear.addEventListener('click',()=>{
    search.value='';state.q='';clearTimeout(search.timer);sync();run(reloadLibrary);search.focus({preventScroll:true});
  });
  search.addEventListener('input',event=>{if(!event.isComposing){schedule();sync();}});
  search.addEventListener('compositionstart',()=>clearTimeout(search.timer));
  search.addEventListener('compositionend',()=>{schedule();sync();});
  search.addEventListener('keydown',event=>{
    if(event.isComposing)return;
    if(event.key==='Escape'&&search.value){event.preventDefault();search.value='';state.q='';clearTimeout(search.timer);sync();run(reloadLibrary);}
  });
  sync();
  return wrap;
}

function catalogTools(){
  return node('div',{class:'catalog-tools'},
    searchField(),
    node('div',{class:'catalog-filters'},projectFilter(),sourcePicker()),
    node('div',{class:'catalog-filter-actions',hidden:''}),
    node('span',{class:'visually-hidden search-announcer',role:'status','aria-live':'polite'})
  );
}

// ---------- catalog ----------
function sessionRow(item,groupedByDay=false){
  const selected=state.native?.id===item.id,project=state.group?null:sessionProjectName(item)||'未归类';
  const date=new Date(item.updated_at||NaN);
  const fullTime=Number.isFinite(date.getTime())?timeFormat.format(date):null;
  const stamp=fullTime
    ?node('time',{class:'item-time',datetime:date.toISOString(),title:fullTime},groupedByDay?rowTimeFormat.format(date):fullTime)
    :node('span',{class:'item-time'},'时间未知');
  const link=node('a',{class:'session-open',href:sessionUrl(item),title:item.title||'未命名会话'});
  if(selected)link.setAttribute('aria-current','true');
  link.append(
    node('span',{class:'item-title'},item.title||'未命名会话'),
    stamp,
    node('span',{class:'item-meta'},
      project?node('span',{class:'session-project-name',title:item.cwd||project},project):null,
      item.share_excluded?node('span',{class:'item-sharing'},'已排除共享'):null,
      badge(item.harness))
  );
  link.addEventListener('click',event=>{
    if(event.metaKey||event.ctrlKey||event.shiftKey||event.altKey||event.button!==0)return;
    event.preventDefault();run(()=>selectNative(item));
  });
  const copy=node('button',{class:'session-copy',type:'button','aria-label':'复制这段会话的链接',title:'复制链接'},icon('link'));
  copy.addEventListener('click',event=>{event.stopPropagation();run(()=>copyConversationLink(item));});
  return node('div',{class:'session-item'+(selected?' selected':'')+(item.share_excluded?' excluded':''),'data-session-id':item.id},link,copy);
}

function catalogFooter(summary){
  const total=state.groups.reduce((sum,group)=>sum+group.count,0);
  const sources=summary?.sources||[];
  const stale=sources.some(source=>source.health&&source.health!=='ok'||source.freshness==='stale_check');
  const recent=sources.reduce((best,source)=>source.checked_ago_ms!=null&&(best==null||source.checked_ago_ms<best)?source.checked_ago_ms:best,null);
  const freshness=!sources.length?'还没有历史来源':recent==null?'上次检查未知':recent<10000?'刚刚检查':recent<60000?Math.max(1,Math.round(recent/1000))+' 秒前检查':recent<3600000?Math.max(1,Math.round(recent/60000))+' 分钟前检查':Math.round(recent/3600000)+' 小时前检查';
  const footer=node('footer',{class:'catalog-foot'},node('span',{},'已收录 '+total.toLocaleString()+' 段会话 · '+freshness));
  if(stale)footer.append(node('button',{class:'link-action',type:'button',onClick:()=>run(()=>navigate('settings',{focus:'sources'}))},'有来源待确认，查看同步'));
  return footer;
}

function moveSessionFocus(event){
  if(!['ArrowDown','ArrowUp','Home','End'].includes(event.key)||!event.target.matches('.session-open'))return;
  const rows=[...event.currentTarget.querySelectorAll('.session-open')].filter(row=>!row.closest('details:not([open])'));
  const index=rows.indexOf(event.target);
  const next=event.key==='Home'?0:event.key==='End'?rows.length-1:index+(event.key==='ArrowDown'?1:-1);
  event.preventDefault();rows[Math.max(0,Math.min(rows.length-1,next))]?.focus();
}

function renderCatalog(keepPosition=false){
  const catalog=$('catalog');if(!catalog)return;
  const oldList=catalog.querySelector('.session-list'),scrollTop=keepPosition?oldList?.scrollTop:0,focusedId=keepPosition?document.activeElement?.closest?.('.session-item')?.dataset.sessionId:null;
  // Appending replaces the whole list; remember whether the load-more button had focus.
  const focusInPagination=Boolean(oldList&&document.activeElement?.closest?.('.pagination'));
  const tools=catalog.querySelector('.catalog-tools')||catalogTools();
  tools.querySelector('.source-picker').update();paintProjectFilter();
  const announcer=tools.querySelector('.search-announcer');
  if(announcer){
    const query=state.q.trim();
    if(!query||state.catalogLoading)setText(announcer,'');
    else if(state.searchError)setText(announcer,state.searchError);
    else{
      const sessions=state.sessions.length,hits=state.searchHits.length;
      setText(announcer,hits&&sessions?'找到 '+hits+' 条聊天内容、'+sessions+' 段相关会话':hits?'找到 '+hits+' 条聊天内容':sessions?'找到 '+sessions+' 段相关会话':'没有匹配的会话，试试其他项目或来源。');
    }
  }
  const list=node('div',{class:'session-list'});
  // A quiet skeleton keeps the first paint from looking like an empty state.
  if(state.catalogLoading&&!state.sessions.length&&!state.searchHits.length){
    const skeleton=node('div',{class:'session-skeleton','aria-hidden':'true'});
    for(let index=0;index<5;index++)skeleton.append(node('div',{class:'skeleton-row'}));
    list.append(skeleton);
  }
  if(state.q){
    if(state.searchError)list.append(node('p',{class:'notice',role:'status'},state.searchError));
    if(state.searchHits.length){
      list.append(node('h2',{class:'result-label'},state.searchHits.length>=12?'聊天内容（前 12 条）':'聊天内容（'+state.searchHits.length+' 条）'));
      for(const hit of state.searchHits)list.append(node('button',{type:'button',class:'search-result',onClick:()=>run(()=>readSearchHit(hit))},
        node('div',{class:'message-head'},badge(hit.harness),node('span',{},hit.title||'未命名会话'),node('span',{class:'hit-kind'},historyKinds[hit.kind]||'记录')),
        node('p',{},...snippetParts(hit.snippet))));
    }else if(Array.from(state.q.trim()).length<3)list.append(node('p',{class:'catalog-hint'},'搜索聊天内容时，请输入至少 3 个字。'));
    if(state.sessions.length)list.append(node('h2',{class:'result-label'},'相关会话'));
  }
  let lastDay='';
  for(const item of state.sessions.filter(item=>!lowSignal(item))){
    const label=dayLabel(item.updated_at);
    if(label!==lastDay){lastDay=label;list.append(node('div',{class:'day-label'},label));}
    list.append(sessionRow(item,true));
  }
  const quiet=state.sessions.filter(lowSignal);
  if(quiet.length){
    const fold=node('details',{class:'quiet-fold'},node('summary',{},quiet.length+' 段未命名或子代理会话'));
    fold.open=Boolean(keepPosition&&catalog.querySelector('.quiet-fold')?.open);
    for(const item of quiet)fold.append(sessionRow(item));
    list.append(fold);
  }
  if(!state.sessions.length&&!state.searchHits.length&&!state.catalogLoading){
    const actions=node('div',{class:'loading-actions'});
    if(state.q)actions.append(button('清空搜索',()=>{state.q='';const field=document.querySelector('#session-search');if(field)field.value='';run(reloadLibrary);},'quiet'));
    else if(state.source)actions.append(button('查看全部来源',()=>{state.source='';run(reloadLibrary);},'quiet'));
    else if(state.group)actions.append(button('查看全部项目',()=>{state.group=null;state.q='';state.source='';localStorage.removeItem('sessora-last-project');run(reloadLibrary);},'quiet'));
    const emptyState=empty(
      state.q?'没有匹配的会话':state.source?'这个来源下还没有会话':state.group?'这个项目还没有可读取的会话':'还没有收录到会话',
      state.q?'换个关键词，或切换上方项目和来源。':state.source?'换个来源，或在原来的工具继续对话。':state.group?'在原来的工具继续对话，收录后就会出现在这里。':'在 Antigravity、Codex、DSH、ZCode 或 Claude 中开始对话后会自动出现在这里。',
      actions);
    emptyState.classList.add('catalog-empty');
    list.append(emptyState);
  }
  list.addEventListener('keydown',moveSessionFocus);
  if(state.cursor)list.append(node('div',{class:'pagination'},button('加载更多会话',()=>loadSessions(true))));
  if(oldList)oldList.replaceWith(list);else catalog.replaceChildren(tools,list);
  if(!catalog.querySelector('.catalog-foot'))catalog.append(catalogFooter(state.summary));
  if(scrollTop)list.scrollTop=scrollTop;
  if(focusedId)list.querySelector('.session-item[data-session-id="'+CSS.escape(focusedId)+'"] .session-open')?.focus({preventScroll:true});
  if(focusInPagination){
    // Keep keyboard users in the catalog: next page button, or the last row once complete.
    const next=list.querySelector('.pagination .button')||[...list.querySelectorAll('.session-open')].filter(link=>!link.closest('details:not([open])')).at(-1);
    next?.focus({preventScroll:true});
  }
}

async function loadSessions(append=false,keepPosition=append){
  const epoch=state.epoch,query=state.q.trim(),search=!append&&Array.from(query).length>=3;
  const full=search?rpc('sessions.search',{q:query,harness:state.source||undefined,directory_group:state.group?.key,messages_only:searchMessagesOnly||undefined,limit:12,max_chars:6000}).then(value=>({value}),error=>({error})):Promise.resolve(null);
  try{
    const [page,hits]=await Promise.all([rpc('sessions.list',{limit:30,harness:state.source||undefined,q:query||undefined,cursor:append?state.cursor:undefined,directory_group:state.group?.key}),full]);
    if(epoch!==state.epoch)return false;state.catalogLoading=false;
    state.sessions=append?[...state.sessions,...page.sessions]:page.sessions;state.cursor=page.next_cursor;
    if(!append){state.searchHits=hits?.value?.hits||[];state.searchError=hits?.error?'正文搜索暂时不可用，标题结果仍可查看。请稍后重试。':null;if(hits?.error?.code==='UNAUTHORIZED')throw hits.error;}
    renderCatalog(keepPosition);return true;
  }catch(error){
    if(epoch!==state.epoch)return false;if(error.code==='UNAUTHORIZED')throw error;
    state.catalogLoading=false;if(!append){state.sessions=[];state.cursor=null;state.searchHits=[];}
    renderCatalog();$('catalog')?.replaceChildren(node('div',{class:'catalog-error',role:'status'},node('p',{},'会话列表暂未读到'),node('p',{class:'subtitle'},errorText(error)),button('重试',async()=>{await reloadLibrary();const row=document.querySelector('.session-open');if(row)row.focus({preventScroll:true});else document.getElementById('page-title')?.focus({preventScroll:true});},'quiet')));
    if(!append&&$('detail'))$('detail').replaceChildren(retryPanel('暂时无法读取会话',error,reloadLibrary));
    return false;
  }
}

async function reloadLibrary(){
  deferredSessionId=null;const epoch=++state.epoch;state.native=null;state.events=[];state.eventCursor=null;state.linkedEvent=null;$('workspace').classList.remove('detail-open');document.title='对话与续聊 · Sessora';
  if(!await loadSessions()||epoch!==state.epoch)return;
  if(state.sessions.length)await previewSession(state.sessions[0]);else renderOverview();
  syncRoute();
}

function previewSession(item,reveal=false){
  if(!narrowWorkspace.matches||reveal)return selectNative(item,Boolean(reveal&&narrowWorkspace.matches));
  deferredSessionId=item.id;renderOverview();
}
narrowWorkspace.addEventListener('change',()=>{
  if(narrowWorkspace.matches||!deferredSessionId||state.view!=='library')return;
  const item=state.sessions.find(row=>row.id===deferredSessionId)||state.sessions[0];
  if(item)run(()=>selectNative(item,false));
});

// ---------- reader ----------
function bindReaderSwipe(detail){
  let start=null;
  const begin=event=>{
    if(!narrowWorkspace.matches||!$('workspace')?.classList.contains('detail-open'))return;
    if(event.pointerType&&event.pointerType!=='touch')return;
    if(event.clientX>28)return;
    start={x:event.clientX,y:event.clientY,id:event.pointerId};
  };
  const end=event=>{
    if(!start||event.pointerId!==start.id)return;
    const dx=event.clientX-start.x,dy=event.clientY-start.y;
    start=null;
    if(dx<70||Math.abs(dy)>60)return;
    closeReader();
  };
  detail.addEventListener('pointerdown',begin,{passive:true});
  detail.addEventListener('pointerup',end);
  detail.addEventListener('pointercancel',()=>{start=null;});
}
function closeReader(){
  $('workspace')?.classList.remove('detail-open');
  const row=$('catalog')?.querySelector('.selected .session-open');
  row?.scrollIntoView({block:'nearest',inline:'nearest'});
  row?.focus({preventScroll:true});
}
function backButton(){
  const control=node('button',{class:'button mobile-back',type:'button'},icon('back'),'返回列表');
  control.addEventListener('click',closeReader);
  return control;
}

function closeOptionsSheet(){document.querySelector('.options-scrim')?.remove();document.body.classList.remove('sheet-open');currentOptions=null;}

async function selectNative(item,reveal=true,eventId=null){
  deferredSessionId=null;closeOptionsSheet();promptsOnly=false;forceScrollBottom=false;state.native=item;state.events=[];state.eventCursor=null;state.linkedEvent=eventId;state.epoch++;
  const catalog=$('catalog'),previous=catalog?.querySelector('.session-item.selected');
  const next=catalog?.querySelector('[data-session-id="'+CSS.escape(item.id)+'"]');
  if(previous!==next){previous?.classList.remove('selected');previous?.querySelector('.session-open')?.removeAttribute('aria-current');next?.classList.add('selected');next?.querySelector('.session-open')?.setAttribute('aria-current','true');}
  if(reveal)$('workspace').classList.add('detail-open');
  const detail=$('detail');
  detail.replaceChildren(backButton(),node('div',{class:'loading',role:'status'},'正在读取历史…'));
  if(reveal&&narrowWorkspace.matches)detail.focus({preventScroll:true});
  setPageTitleForSelection(item);syncRoute();await loadHistory();
}

async function toggleShareExclude(item,buttonEl){
  if(!item||buttonEl.disabled)return;
  const next=!Boolean(item.share_excluded);
  buttonEl.disabled=true;
  try{
    const res=await rpc('sessions.exclude',{uid:item.id,excluded:next});
    const flag=res.share_excluded?1:0;
    item.share_excluded=flag;
    for(const row of state.sessions)if(row.id===item.id)row.share_excluded=flag;
    const wasOpen=Boolean(document.querySelector('.conversation-info')?.open);
    if(state.native?.id===item.id){
      state.native.share_excluded=flag;
      renderReader();
      if(wasOpen){
        const menu=document.querySelector('.conversation-info');
        if(menu){menu.open=true;menu.querySelector('.reader-exclude')?.focus({preventScroll:true});}
      }
    }
    renderCatalog(true);
    toast(res.share_excluded?'已将该会话排除在跨端共享之外（不删本地记录）':'已恢复该会话的跨端共享资格');
  }finally{
    if(buttonEl.isConnected)buttonEl.disabled=false;
  }
}

function renderReader(){
  const item=state.native,detail=$('detail');if(!detail)return;
  closeOptionsSheet();
  const logs=node('input',{type:'checkbox'});logs.checked=showTools;
  logs.addEventListener('change',()=>{showTools=logs.checked;localStorage.setItem('sessora-show-tools',String(showTools));state.eventCursor=null;run(()=>loadHistory());});
  const msgOnly=node('input',{type:'checkbox'});msgOnly.checked=searchMessagesOnly;
  msgOnly.addEventListener('change',()=>{searchMessagesOnly=msgOnly.checked;localStorage.setItem('sessora-search-messages-only',String(searchMessagesOnly));if(state.q.trim())run(()=>loadSessions());});
  const feedback=node('p',{class:'option-feedback',role:'status','aria-live':'polite'});
  const excluded=Boolean(item.share_excluded);
  const excludeBtn=button(excluded?'已排除共享':'排除共享',()=>toggleShareExclude(item,excludeBtn),'quiet reader-exclude');
  excludeBtn.setAttribute('aria-pressed',String(excluded));
  excludeBtn.title=excluded?'已从跨端共享排除，点击可恢复共享':'点击后禁止其他 AI 自动读取这段会话（不删除本地记录）';
  const promptsBtn=button('只看提问',()=>{
    promptsOnly=!promptsOnly;
    promptsBtn.setAttribute('aria-pressed',String(promptsOnly));
    renderHistory();
  },'quiet reader-prompts-toggle');
  promptsBtn.setAttribute('aria-pressed',String(promptsOnly));
  promptsBtn.hidden=Boolean(state.linkedEvent);
  const copy=button('复制链接',()=>copyConversationLink(item),'quiet reader-copy');
  copy.prepend(icon('link'));
  const copyQuestion=button('复制提问',()=>copyContinuationQuestion(item),'quiet');
  copyQuestion.title='用于已连接的 AI 工具';
  const options=node('details',{class:'conversation-info'},node('summary',{},'更多'),
    node('div',{class:'conversation-option-list'},
      button('搜索这段会话',()=>searchDialog({uid:item.id}),'quiet'),
      copyQuestion,
      button('连接 AI 工具',()=>navigate('integration',state.group?{group:state.group.key}:{}),'quiet'),
      button('重新读取记录',async()=>{feedback.textContent='正在读取…';const ok=await loadHistory();if(feedback.isConnected)feedback.textContent=ok?'已读取最新收录的记录。':'读取未完成，请在记录区重试。';},'quiet'),
      excludeBtn,
      node('label',{class:'log-toggle'},logs,node('span',{},'显示工具日志')),
      node('label',{class:'search-scope-toggle'},msgOnly,node('span',{},'搜索仅看对话正文')),
      feedback,
      node('p',{class:'option-directory'},item.cwd||'工作目录未知'),
      button('关闭',()=>{options.open=false;options.querySelector('summary')?.focus({preventScroll:true});},'quiet options-close')));
  const scrim=node('div',{class:'options-scrim','aria-hidden':'true'});
  const closeSheet=()=>{options.open=false;options.querySelector('summary')?.focus({preventScroll:true});};
  scrim.addEventListener('click',closeSheet);
  let sheetGuard=null,sheetShift=false;
  const syncScrim=()=>{
    if(options.open&&narrowWorkspace.matches){
      if(!scrim.isConnected)document.body.append(scrim);document.body.classList.add('sheet-open');
      if(!sheetGuard){
        sheetGuard=event=>{
          if(!options.open||!narrowWorkspace.matches)return;
          if(options.contains(event.target))return;
          const items=[...options.querySelectorAll('button,input,summary,[tabindex]:not([tabindex="-1"])')].filter(element=>element.offsetParent);
          ((sheetShift?items.at(-1):items[0])||options.querySelector('summary'))?.focus({preventScroll:true});
        };
        document.addEventListener('focusin',sheetGuard);
      }
    }else{scrim.remove();document.body.classList.remove('sheet-open');if(sheetGuard){document.removeEventListener('focusin',sheetGuard);sheetGuard=null;}}
  };
  options.addEventListener('toggle',syncScrim);
  if(scrimSync)narrowWorkspace.removeEventListener('change',scrimSync);
  scrimSync=syncScrim;narrowWorkspace.addEventListener('change',syncScrim);
  options.addEventListener('keydown',event=>{
    if(event.key==='Tab')sheetShift=event.shiftKey;
    if(event.key==='Escape'&&options.open){event.preventDefault();closeSheet();return;}
    if(event.key!=='Tab'||!options.open||!narrowWorkspace.matches)return;
    const items=[...options.querySelectorAll('button,input,summary,[tabindex]:not([tabindex="-1"])')].filter(element=>element.offsetParent);
    if(!items.length)return;
    const first=items[0],last=items.at(-1),active=document.activeElement;
    if(event.shiftKey&&active===first){event.preventDefault();last.focus();}
    else if(!event.shiftKey&&active===last){event.preventDefault();first.focus();}
  });
  currentOptions={options,closeSheet};
  const project=sessionProjectName(item)||'未归类';
  detail.classList.add('native-detail');detail.dataset.uid=item.id;
  const history=node('div',{id:'history',tabindex:'0',role:'region','aria-label':'会话正文，可键盘滚动'});
  history.addEventListener('scroll',syncLatestButton,{passive:true});
  if(!detail.dataset.latestBound){detail.dataset.latestBound='1';detail.addEventListener('scroll',syncLatestButton,{passive:true});}
  detail.replaceChildren(
    node('header',{class:'reader-head'},backButton(),
      node('h2',{class:'detail-title',title:item.title||'未命名会话'},item.title||'未命名会话'),
      node('div',{class:'reader-tools'},promptsBtn,copy,options)),
    node('div',{class:'conversation-meta'},
      node('span',{class:'reader-project',title:item.cwd||project},icon('folder'),node('span',{class:'session-project-name'},project)),
      node('span',{class:'item-time'},time(item.updated_at)),
      badge(item.harness),
      excluded?chip('不参与跨端共享','warn reader-excluded-chip'):null),
    ...(item.source_state==='source_deleted'?[node('div',{class:'notice warning'},'源会话已删除，中心保留已导入的历史。')]:[]),
    history
  );
  mountContinuation(item,detail);renderHistory();
}

const copiedContinuations=new Set();
const copiedNotice='已复制，可粘贴到新对话。';
const continuationTools=['codex','dsh','zcode','claude','antigravity'];
function copyContinuationQuestion(item){
  const project=sessionProjectName(item)||'当前项目';
  const sourceLabel=sourceNames[harness(item.harness)]||'另一个 AI';
  const sample='请查阅「'+project+'」项目中 '+sourceLabel+' 的「'+(item.title||'这段对话')+'」会话，然后继续当前任务。';
  return copyText(sample,'已复制提问，可发给已连接的 AI。');
}

function mountContinuation(item,detail){
  const saved=copiedContinuations.has(item.id);
  const status=node('p',{class:'continuation-feedback',role:'status','aria-live':'polite'},saved?copiedNotice:'');
  const text=node('textarea',{readonly:'',hidden:'',rows:'4','aria-label':'可手动复制的前情'});
  const pane=node('section',{class:'continuation-bar','aria-label':'续聊'});
  const copy=button('复制前情',()=>copyContext(copy),'primary');
  const targets=node('div',{class:'continuation-targets',id:'continuation-targets',popover:'auto',role:'group','aria-label':'选择要打开的 AI 工具'});
  const launch=node('button',{type:'button',class:'button continuation-launch',popovertarget:targets.id,
    'aria-controls':targets.id,'aria-expanded':'false'},'复制并打开',icon('chevron'));
  const choices=continuationTools.map(target=>button(sourceNames[target],()=>{
    targets.hidePopover();
    return copyContext(launch,target);
  },'quiet'));
  choices[0].autofocus=true;
  targets.append(...choices);
  targets.addEventListener('beforetoggle',event=>{
    if(event.newState!=='open')return;
    const bounds=launch.getBoundingClientRect(),width=Math.min(184,innerWidth-24);
    targets.style.width=width+'px';
    targets.style.left=Math.max(12,Math.min(bounds.right-width,innerWidth-width-12))+'px';
    targets.style.bottom=(innerHeight-bounds.top+6)+'px';
    targets.style.maxHeight=Math.max(0,bounds.top-18)+'px';
  });
  targets.addEventListener('toggle',event=>launch.setAttribute('aria-expanded',String(event.newState==='open')));
  targets.addEventListener('focusout',event=>{
    if(event.relatedTarget!==launch&&!targets.contains(event.relatedTarget)&&targets.matches(':popover-open'))targets.hidePopover();
  });

  async function copyContext(control,target=null){
    if(control.disabled)return;
    copy.disabled=launch.disabled=true;
    control.setAttribute('aria-busy','true');
    status.dataset.state='pending';
    setText(status,'正在整理前情…');
    let copied=false;
    try{
      await projectForNative(item);
      const snapshot=await rpc('handoff.prepare',{uid:item.id});
      if(!pane.isConnected)return;
      text.value=snapshot.prompt;
      try{await navigator.clipboard.writeText(snapshot.prompt);}
      catch{
        if(!pane.isConnected)return;
        text.hidden=false;
        text.focus();
        text.select();
        throw new Error('无法自动复制，请手动复制下方内容。');
      }
      copied=true;
      if(!pane.isConnected)return;
      copiedContinuations.delete(item.id);
      copiedContinuations.add(item.id);
      if(copiedContinuations.size>32)copiedContinuations.delete(copiedContinuations.values().next().value);
      text.hidden=true;
      const targetLabel=sourceNames[target];
      if(target){
        setText(status,'已复制，正在打开 '+targetLabel+'…');
        await rpc('integration.open',{harness:target});
      }
      if(pane.isConnected){
        status.dataset.state='success';
        setText(status,target?'已复制并打开 '+targetLabel+'，可直接粘贴。':copiedNotice);
      }
    }catch(error){
      if(pane.isConnected){
        status.dataset.state='error';
        setText(status,(copied?'前情已复制。':'')+errorText(error));
      }
    }finally{
      copy.disabled=launch.disabled=false;
      control.removeAttribute('aria-busy');
      if(pane.isConnected)restoreFocus(control);
    }
  }

  pane.append(node('div',{class:'continuation-actions'},copy,launch,targets),status,text);
  if(saved)status.dataset.state='success';
  detail.append(pane);
}
async function projectForNative(item){
  if(!item.cwd)throw new Error('这段对话没有工作目录，无法整理项目前情。');
  let group=state.groups.find(entry=>entry.directories?.includes(item.cwd));
  if(!group||!group.project_id){
    const path=item.cwd,name=item.cwd.split('/').filter(Boolean).at(-1)||'项目';
    try{await rpc('project.create',{root:path,name});}catch(error){if(error.code!=='PROJECT_EXISTS')throw error;}
    await loadGroups();group=state.groups.find(entry=>entry.directories?.includes(item.cwd))||null;
  }
  if(!group?.project_id)throw new Error('无法登记这段会话所属的项目，请到「连接 AI 工具」重试。');
  return group.project_id;
}

async function loadHistory(append=false){
  const epoch=state.epoch;if(!state.native)return false;
  try{
    const uid=state.native.id;
    const params=state.linkedEvent
      ?{uid,event_id:state.linkedEvent,max_chars:24000}
      :{uid,...(!showTools?{messages_only:true}:{}),metadata_window:true,limit:append?50:100,max_chars:24000,cursor:append?state.eventCursor:undefined};
    const page=await rpc('sessions.read',params);
    if(epoch!==state.epoch)return false;
    const cap=narrowWorkspace.matches?100:200;
    state.events=append?[...state.events,...page.events].slice(-cap):page.events;
    state.eventCursor=page.next_cursor;
    if($('history')&&$('detail')?.dataset.uid===state.native.id)renderHistory(append);else renderReader();
    return true;
  }catch(error){
    if(epoch!==state.epoch)return false;if(error.code==='UNAUTHORIZED')throw error;
    if(error.code==='CURSOR_STALE'&&append){toast('历史已有更新，已重新加载最近记录');return loadHistory();}
    const panel=retryPanel(append?'较早的历史暂未读到':'历史暂时无法读取',error,()=>loadHistory(append));
    if(append&&$('history'))$('history').append(panel);else if($('history'))$('history').replaceChildren(panel);else if(state.native)$('detail').replaceChildren(backButton(),panel);
    return false;
  }
}
function syncLatestButton(){
  const history=document.getElementById('history'),latest=history?.querySelector('.history-latest'),detail=document.getElementById('detail');
  if(!history||!latest||!detail)return;
  const scroller=history.scrollHeight>history.clientHeight+1?history:detail;
  latest.hidden=scroller.scrollHeight-scroller.scrollTop-scroller.clientHeight<90;
}
function renderHistory(append=false){
  const container=$('history');if(!container)return;
  if(state.linkedEvent){
    const event=state.events[0];
    const openConversation=button('查看整段会话',async()=>{
      const item=state.native;
      await selectNative(item,true);
      if(state.native===item&&!state.linkedEvent)restoreFocus($('history'));
    },'quiet');
    container.replaceChildren(
      node('div',{class:'history-caption'},node('span',{},'消息原文'),openConversation),
      event?node('div',{class:'timeline'},message(event)):node('p',{class:'notice'},'这条消息可能已更新或移除。')
    );
    return;
  }
  // The reader scrolls #history itself; fall back to the detail pane if a layout ever moves it.
  const detailPane=container.closest('.detail')||container;
  const effectiveHost=()=>container.scrollHeight>container.clientHeight+1?container:detailPane;
  const scrollHost=effectiveHost();
  const existing=container.querySelector('.timeline'),atBottom=scrollHost.scrollHeight-scrollHost.scrollTop-scrollHost.clientHeight<90,anchor=existing&&[...existing.children].find(element=>element.getBoundingClientRect().bottom>scrollHost.getBoundingClientRect().top),offset=anchor?.getBoundingClientRect().top;
  const focusInToolbar=Boolean(container.querySelector('.toolbar')?.contains(document.activeElement));
  const reuse=new Map(existing?[...existing.children].map(element=>[element.dataset.eventId,element]):[]);container.replaceChildren();
  if(!state.events.length){
    container.append(node('div',{class:'notice'},showTools?'还没有可展示的历史。新内容汇入中心后会在此更新。':'还没有可显示的问答。打开「更多 → 显示工具日志」可查看工具记录。'));
    return;
  }
  const allStream=state.events.slice().reverse();
  const stream=promptsOnly?allStream.filter(event=>event.kind==='message.user'):allStream;
  container.append(node('div',{class:'history-caption'},
    node('span',{},promptsOnly?'只看我提出的 '+stream.length+' 个问题':'已载入 '+state.events.length+(showTools?' 条记录':' 条问答')),
    node('span',{},'按时间顺序阅读')));
  if(state.eventCursor)container.append(node('div',{class:'toolbar'},button('加载更早的消息',()=>loadHistory(true),'quiet')));
  if(!stream.length&&promptsOnly){
    container.append(node('div',{class:'notice'},'已载入的消息里暂时没有匹配的用户提问，点击「只看提问」可切回完整对话。'));
    return;
  }
  let previousKey=null;const timeline=node('div',{class:'timeline'});
  for(const event of stream){
    const key=messageKey(event),continued=previousKey!==null&&key!==null&&key===previousKey;previousKey=key;
    const old=reuse.get(event.event_id),revision=String(event.event_revision||event.body_ref||'');
    const row=old?.dataset.revision===revision?old:message(event,undefined,continued);
    row.dataset.revision=revision;row.classList.toggle('continued',continued);
    timeline.append(row);
  }
  container.append(timeline);
  const snapToBottom=!append&&!pendingFocusEventId&&(forceScrollBottom||atBottom||!existing);
  forceScrollBottom=false;
  const latest=button('回到最新消息',()=>{
    forceScrollBottom=true;
    run(()=>loadHistory());
    const host=effectiveHost();
    host.scrollTop=host.scrollHeight;
    syncLatestButton();
  },'quiet history-latest');
  latest.hidden=snapToBottom;container.append(latest);
  if(focusInToolbar){
    // The toolbar is rebuilt on append and disappears after the first page; never drop focus to <body>.
    const next=container.querySelector('.toolbar .button');
    if(next)next.focus({preventScroll:true});
    else{container.tabIndex=-1;container.focus({preventScroll:true});}
  }
  if(snapToBottom){
    // Snap immediately when full message heights are laid out so Frame 1 opens at the bottom.
    const host=effectiveHost();
    if(host.scrollHeight>host.clientHeight+1)host.scrollTop=host.scrollHeight;
  }
  requestAnimationFrame(()=>{
    if(!container.isConnected)return;
    if(pendingFocusEventId){
      const match=timeline.querySelector('[data-event-id="'+CSS.escape(pendingFocusEventId)+'"]');
      pendingFocusEventId=null;
      if(match){
        match.classList.add('hit-highlight');
        match.scrollIntoView({block:'center',inline:'nearest'});
        syncLatestButton();
        return;
      }
    }
    // Measure again after filling: an empty #history is not scrollable yet until layout settles.
    const host=effectiveHost();
    if(append&&anchor?.isConnected&&offset!=null)host.scrollTop+=anchor.getBoundingClientRect().top-offset;
    else if(snapToBottom)host.scrollTop=host.scrollHeight;
    syncLatestButton();
  });
}
function messageKey(event){
  const kind=event.kind||'';
  if(kind!=='message.user'&&kind!=='message.assistant')return null;
  return kind+'|'+harness(event.harness||state.native?.harness);
}
function toolSummaryText(event,text){
  const line=String(text||'').split('\n').map(part=>part.trim()).find(Boolean)||'';
  const short=line.length>56?line.slice(0,56)+'…':line;
  const base=event.kind==='file.change'?'文件改动':event.kind==='tool.result'?'工具结果':'工具调用';
  return short?base+' · '+short:base+' · '+(event.kind||'record');
}
function message(event,readScope=null,continued=false){
  const kind=event.kind||'',isUser=kind==='message.user',isTool=kind.startsWith('tool.')||kind==='file.change',source=harness(event.harness||state.native?.harness);
  const avatar=node('span',{class:'avatar','aria-hidden':isUser?undefined:'true'},
    isUser?'我':isTool?icon('terminal'):sourceMark(source));
  const author=isUser?null:node('span',{class:'author'},
    kind==='message.assistant'?(names[source]||'Agent'):kind==='file.change'?'文件改动':isTool?'工具记录':'记录');
  let originalText=event.text||event.preview||'';
  const scope=readScope||{uid:state.native?.id};
  const actions=node('div',{class:'message-actions'});let offset=event.next_offset;
  const tools=[];
  if(!isTool){
    if(originalText.trim())tools.push(node('button',{type:'button',class:'icon-button',title:'复制正文','aria-label':'复制正文',
      onClick:()=>{void copyText(originalText,offset==null?'已复制消息正文':'已复制当前片段');}},icon('copy')));
    if(scope.uid&&event.event_id)tools.push(node('button',{type:'button',class:'icon-button',title:'复制消息链接','aria-label':'复制消息链接',
      onClick:()=>{void copyConversationLink({id:scope.uid},event.event_id);}},icon('link')));
  }
  const box=node('article',{class:'message '+(isUser?'user':isTool?'tool':'assistant')+(continued?' continued':''),'data-event-id':event.event_id},
    node('div',{class:'message-head'},avatar,author,node('span',{},time(event.source_ts)),
      event.content_complete===false||event.content_complete===0?chip('摘要','quiet'):null));
  const text=isTool?node('pre',{class:'message-body'}):markdown(originalText);
  function more(){
    actions.replaceChildren(...tools);
    if(offset===null||offset===undefined)return;
    const load=button('继续读取完整正文',async()=>{
      load.disabled=true;load.textContent='正在读取…';
      try{
        const result=await rpc('sessions.read',{...scope,event_id:event.event_id,offset,max_chars:16000}),next=result.events[0];
        if(next){
          originalText+=next.text;
          if(isTool)text.textContent=originalText;else renderMarkdown(text,originalText);
          offset=next.next_offset;more();
          // The clicked control is replaced; keep focus in the message instead of <body>.
          const nextButton=actions.querySelector('.button')||actions.querySelector('button');
          if(nextButton)nextButton.focus({preventScroll:true});
          else{box.setAttribute('tabindex','-1');box.focus({preventScroll:true});}
        }
      }finally{if(load.isConnected){load.disabled=false;load.textContent='继续读取完整正文';}}
    });
    actions.append(load);
  }
  if(isTool){
    let loaded=false;
    const bodyWrap=node('div',{class:'tool-lazy-body'});
    const details=node('details',{class:'tool-capsule'},node('summary',{},toolSummaryText(event,originalText)),bodyWrap);
    details.addEventListener('toggle',()=>{
      if(!details.open||loaded)return;
      loaded=true;
      if((event.content_complete===false||event.content_complete===0)&&!originalText){
        bodyWrap.replaceChildren(node('p',{class:'hint',role:'status'},'正在读取详情…'));
        void run(async()=>{
          const result=await rpc('sessions.read',{...scope,event_id:event.event_id,offset:0,max_chars:16000}),full=result.events[0];
          if(!bodyWrap.isConnected)return;
          originalText=full?.text||originalText;
          offset=full?.next_offset??null;
          text.textContent=originalText||'（无文本载荷）';
          more();
          bodyWrap.replaceChildren(text,actions);
        });
      }else{
        text.textContent=originalText||'（无文本载荷）';
        more();
        bodyWrap.replaceChildren(text,actions);
      }
    });
    box.append(details);
    return box;
  }
  box.append(node('div',{},text,actions));
  more();return box;
}

async function openHitInReader(hit){
  if((hit.kind?.startsWith('tool.')||hit.kind==='file.change')&&!showTools){
    showTools=true;localStorage.setItem('sessora-show-tools','true');
  }
  pendingFocusEventId=hit.event_id;
  document.getElementById('dialog')?.close();
  let target=state.sessions.find(item=>item.id===hit.uid);
  if(!target){
    const res=await rpc('sessions.list',{q:hit.title?String(hit.title).slice(0,128):undefined,limit:30,directory_group:state.group?.key,harness:state.source||undefined});
    target=res.sessions.find(item=>item.id===hit.uid)||null;
  }
  if(!target)target={id:hit.uid,harness:hit.harness,title:hit.title||'会话记录',native_id:hit.uid};
  await selectNative(target,true);
}

function readSearchHit(hit,hitList=state.searchHits,index=Math.max(0,(hitList||[]).indexOf(hit))){
  const list=Array.isArray(hitList)&&hitList.length?hitList:[hit];
  const current=Math.max(0,Math.min(list.length-1,index));
  const active=list[current];
  const body=node('div',{class:'search-hit-context'},
    node('div',{class:'search-context-bar'},
      node('span',{class:'search-context-count'},'第 '+(current+1)+' / '+list.length+' 处命中'),
      (()=>{const prev=button('上一处',()=>readSearchHit(list[current-1],list,current-1),'quiet');prev.disabled=current<=0;return prev;})(),
      (()=>{const next=button('下一处',()=>readSearchHit(list[current+1],list,current+1),'quiet');next.disabled=current>=list.length-1;return next;})(),
      button('定位到会话记录',()=>openHitInReader(active),'quiet')),
    node('p',{role:'status'},'正在读取原文…'));
  openDialog(active.title||'会话原文',body);
  (async()=>{
    try{
      const page=await rpc('sessions.read',{uid:active.uid,event_id:active.event_id,max_chars:24000});
      if(!body.isConnected)return;
      const bar=body.querySelector('.search-context-bar');
      body.replaceChildren(bar,node('p',{class:'subtitle'},(names[active.harness]||'Agent')+' 的会话原文'),...(page.events[0]?[message({...page.events[0],harness:active.harness},{uid:active.uid})]:[node('p',{class:'notice'},'这条内容已更新，请重新搜索。')]));
    }catch(error){if(body.isConnected)body.replaceChildren(retryPanel('原文暂时无法读取',error,()=>readSearchHit(active,list,current)));}
  })();
}
function searchDialog(scope){
  const query=node('input',{type:'search',placeholder:'输入关键词搜索原文…',required:'',maxlength:'256',name:'history-search',autocomplete:'off','aria-label':'搜索历史原文'});
  const onlyMsg=node('input',{type:'checkbox'});onlyMsg.checked=searchMessagesOnly;
  const count=node('p',{class:'hint',role:'status'}),hits=node('div',{class:'search-hits'});
  const form=node('form',{class:'form'},query,node('label',{class:'log-toggle'},onlyMsg,node('span',{},'仅搜索对话正文')),node('button',{type:'submit',class:'button'},'搜索'),count,hits);
  let lastHits=[];
  const showResults=()=>{
    const options=document.querySelector('.conversation-info');
    if(options)options.open=false;
    const dialog=document.getElementById('dialog');
    const restore=()=>{dialog.removeEventListener('close',restore);document.querySelector('.conversation-info summary')?.focus({preventScroll:true});};
    dialog.addEventListener('close',restore);
    openDialog('搜索这段会话',form);
  };
  const showHitContext=(index)=>{
    const hit=lastHits[index];if(!hit)return;
    openDialog('命中上下文',node('div',{class:'search-hit-context'},
      node('div',{class:'search-context-bar'},
        (()=>{const back=button('返回搜索结果',showResults,'quiet');back.prepend(icon('back'));return back;})(),
        node('span',{class:'search-context-count'},'第 '+(index+1)+' / '+lastHits.length+' 处'),
        (()=>{const prev=button('上一处',()=>loadHitContext(index-1),'quiet');prev.disabled=index<=0;return prev;})(),
        (()=>{const next=button('下一处',()=>loadHitContext(index+1),'quiet');next.disabled=index>=lastHits.length-1;return next;})()),
      node('p',{role:'status'},'正在读取…')));
  };
  const loadHitContext=async(index,control)=>{
    const hit=lastHits[index];if(!hit)return;
    if(control){control.disabled=true;control.textContent='正在读取…';}
    else showHitContext(index);
    try{
      const page=await rpc('sessions.read',{...scope,event_id:hit.event_id,max_chars:24000});
      const event=page.events[0];if(!event)throw new Error('这条记录暂时无法读取');
      openDialog('命中上下文',node('div',{class:'search-hit-context'},
        node('div',{class:'search-context-bar'},
          (()=>{const back=button('返回搜索结果',showResults,'quiet');back.prepend(icon('back'));return back;})(),
          node('span',{class:'search-context-count'},'第 '+(index+1)+' / '+lastHits.length+' 处'),
          (()=>{const prev=button('上一处',()=>loadHitContext(index-1),'quiet');prev.disabled=index<=0;return prev;})(),
          (()=>{const next=button('下一处',()=>loadHitContext(index+1),'quiet');next.disabled=index>=lastHits.length-1;return next;})()),
        message({...event,harness:hit.harness},scope)));
    }catch(error){
      if(control&&control.isConnected){control.disabled=false;control.textContent='查看上下文';}
      else toast(errorText(error));
    }
  };
  const contextButton=(hit,index)=>{
    const control=button('查看上下文',()=>loadHitContext(index,control));
    return control;
  };
  formSubmit(form,async()=>{
    const result=await rpc('sessions.search',{...scope,q:query.value,messages_only:onlyMsg.checked||undefined,limit:20});
    lastHits=result.hits||[];
    count.textContent=lastHits.length?'找到 '+lastHits.length+' 条匹配':'';
    hits.replaceChildren(...lastHits.map((hit,index)=>node('div',{class:'search-hit'},
      node('div',{class:'search-hit-meta'},badge(hit.harness),node('span',{},historyKinds[hit.kind]||'记录')),
      node('p',{},...snippetParts(hit.snippet)),
      contextButton(hit,index))));
    if(!lastHits.length)hits.append(node('p',{class:'subtitle'},'没有匹配的记录，试试更短或更常见的关键词。'));
  });
  showResults();
}

function renderOverview(){
  const detail=$('detail');if(!detail||state.native)return;
  detail.classList.remove('native-detail');delete detail.dataset.uid;document.title='对话与续聊 · Sessora';
  const actions=node('div',{class:'loading-actions'});
  // Project + source can intersect to an empty view; name the real filters and
  // offer both ways out instead of a generic empty pane.
  const filtered=Boolean(state.source&&state.group);
  if(state.q)actions.append(button('清空搜索',()=>{state.q='';const field=document.querySelector('#session-search');if(field)field.value='';run(reloadLibrary);},'quiet'));
  else if(filtered)actions.append(
    button('查看全部来源',()=>{state.source='';run(reloadLibrary);},'quiet'),
    button('查看全部项目',()=>{state.group=null;state.q='';state.source='';localStorage.removeItem('sessora-last-project');run(reloadLibrary);},'quiet'));
  else actions.append(button('去连接 AI 工具',()=>navigate('integration'),'primary'));
  // Messages can match while no session title does; the pane must not claim nothing was found.
  if(state.q&&state.searchHits.length){
    detail.replaceChildren(empty('找到 '+state.searchHits.length+' 段聊天内容','左侧列出命中的消息，点开其中一条即可阅读原文；也可以换个关键词。',actions));
    return;
  }
  // "清空搜索" lives next to the search field; do not render a second copy here.
  if(state.q){actions.replaceChildren();}
  const noSessions=!state.sessions.length&&!state.group;
  detail.replaceChildren(empty(
    state.q?'没有找到会话':noSessions?'还没有收录到会话':filtered?'这个项目下这个来源还没有会话':state.group?'这个项目还没有可读取的会话':'选一段会话开始阅读',
    state.q?'换个关键词，或切换上方项目和来源。':noSessions?'在 Antigravity、Codex、DSH、ZCode 或 Claude 中开始对话，这里会自动收录；也可以先去连接 AI 工具。':filtered?'换个来源，或切回全部项目看看。':state.group?'在原来的工具里继续对话，收录后就会出现在这里。':'选一段对话查看正文，或复制前情继续聊。',
    actions));
}

// ---------- page ----------
export async function mountLibrary(workspace,options={}){
  state.catalogLoading=true;
  if(!state.groupsLoaded){try{await loadGroups();}catch{/* the empty state below explains the failure */}}
  if(!state.group&&options.group)state.group=groupByKey(options.group);
  if(!state.group&&!options.group){
    const saved=localStorage.getItem('sessora-last-project');
    if(saved&&!isProjectHidden(saved))state.group=groupByKey(saved);
  }
  if(!state.group&&state.groups.length===1)state.group=state.groups[0];
  const catalog=node('aside',{class:'catalog',id:'catalog','aria-label':'会话列表'});
  const detail=node('div',{class:'detail',id:'detail',tabindex:'-1','aria-label':'会话内容'});
  bindReaderSwipe(detail);
  workspace.replaceChildren(catalog,detail);
  catalog.append(catalogTools());
  if(state.groupsError)catalog.append(node('div',{class:'catalog-error',role:'status'},node('p',{},'项目列表暂未读到'),button('重试',async()=>{await reloadLibrary();const row=document.querySelector('.session-open');if(row)row.focus({preventScroll:true});else document.getElementById('page-title')?.focus({preventScroll:true});},'quiet')));
  renderCatalog();detail.append(node('div',{class:'loading',role:'status'},'正在读取…'));
  if(!await loadSessions())return {destroy(){}};
  const eventId=options.uid?.length>0&&options.uid.length<=512&&options.event?.length>0&&options.event.length<=512?options.event:null;
  let selected=options.uid?state.sessions.find(item=>item.id===options.uid):state.sessions[0];
  if(eventId&&!selected){
    try{selected=await rpc('sessions.get',{uid:options.uid});}
    catch(error){if(error.code!=='NOT_FOUND')throw error;}
  }else if(options.uid&&!selected&&options.native){
    const result=await rpc('sessions.list',{q:String(options.native).slice(0,256),limit:30,directory_group:state.group?.key,harness:state.source||undefined});
    selected=result.sessions.find(item=>item.id===options.uid);
    if(selected){state.sessions=[selected,...state.sessions].slice(0,30);renderCatalog();}
  }
  if(selected&&eventId){
    const group=groupByKey(selected.directory_group)||state.groups.find(row=>row.directories?.includes(selected.cwd));
    if(group&&group.key!==state.group?.key){
      state.group=group;
      await loadSessions();
    }
    await selectNative(selected,true,eventId);
  }
  else if(selected)await previewSession(selected,options.reveal);
  else if(eventId){
    workspace.classList.add('detail-open');
    detail.replaceChildren(backButton(),empty('找不到这条消息','这段会话可能已移除。'));
  }else renderOverview();
  paintFooter();
  const onReaderEscape=event=>{
    if(event.key!=='Escape'||event.defaultPrevented||event.isComposing)return;
    if(!narrowWorkspace.matches)return;
    if(!$('workspace')?.classList.contains('detail-open'))return;
    if(document.getElementById('dialog')?.open)return;
    if(document.querySelector('.conversation-info[open]')||document.querySelector('.options-scrim'))return;
    if(document.querySelector('#workspace :popover-open'))return;
    if(event.target instanceof Element&&event.target.closest('input,textarea,select'))return;
    event.preventDefault();closeReader();
  };
  document.addEventListener('keydown',onReaderEscape);
  const controller={
    async refresh(){await reloadLibrary();},
    onSummary(summary,previous){
      paintFooter();
      if(!previous)return;
      if(summary.catalog_seq!==previous.catalog_seq||summary.counts?.sessions!==previous.counts?.sessions){
        run(async()=>{await loadGroups();if(state.linkedEvent)await loadSessions();else await reloadLibrary();});
      }
    },
    focusSearch(){document.querySelector('#session-search')?.focus();},
    destroy(){closeOptionsSheet();document.removeEventListener('keydown',onReaderEscape);if(scrimSync){narrowWorkspace.removeEventListener('change',scrimSync);scrimSync=null;}const search=document.querySelector('#session-search');if(search?.timer)clearTimeout(search.timer);}
  };
  return controller;
}

function paintFooter(){
  const catalog=$('catalog');if(!catalog)return;
  const existing=catalog.querySelector('.catalog-foot');
  const next=catalogFooter(state.summary);
  if(existing)existing.replaceWith(next);else catalog.append(next);
}
