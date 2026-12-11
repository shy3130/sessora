// Shared UI kit: DOM helpers, formatting, dialog/toast, status vocabulary and the RPC bridge.
// Page modules import from here; app.js owns routing and injects rpc/run/navigate.
export const names={codex:'Codex',dsh:'DSH',zcode:'ZCode',claude:'Claude','claude-code':'Claude Code',antigravity:'Antigravity'};
const sourceMarks={codex:'Cx',dsh:'Ds',zcode:'Zc',claude:'Cl','claude-code':'Cc',antigravity:'Ag'};
export const harness=value=>String(value||'').split('-')[0];
export const sourceMark=value=>sourceMarks[value]||sourceMarks[harness(value)]||(names[harness(value)]?.[0]||'A');
export const timeFormat=new Intl.DateTimeFormat('zh-CN',{month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit',hour12:false});
export const time=value=>value&&Number.isFinite(Date.parse(value))?timeFormat.format(new Date(value)):'时间未知';
export const lowSignal=item=>!item.title;
export const plainSnippet=value=>String(value||'')
  .split('\n')
  .filter(line=>!(/^\s*[|:\-\s]+$/.test(line)&&line.includes('-')))
  .join('\n')
  .replace(/!\[[^\]]*\]\([^)]*\)/g,'')
  .replace(/\[([^\]]*)\]\([^)]*\)?/g,'$1')
  .replace(/\]\([^)]*\)?/g,'')
  .replace(/^\s{0,3}(?:[-*+]|\d+\.)\s+/gm,'')
  .replace(/^\s{0,3}#{1,6}\s+/gm,'')
  .replace(/\[[ xX]\]\s*/g,'')
  .replace(/[[\]]/g,'')
  .replace(/\|/g,' ')
  .replace(/[*_`#>~]+/g,'')
  .replace(/\s+/g,' ')
  .trim();
// \uE000/\uE001 wrap FTS matches; they never collide with text or markdown.
export const snippetParts=value=>plainSnippet(value).split(/\uE000|\uE001/).map((part,index)=>index%2?node('mark',{},part):part);
export const dayLabel=value=>{const date=new Date(value);if(isNaN(date.getTime()))return '更早';const now=new Date(),yesterday=new Date(now);yesterday.setDate(now.getDate()-1);return date.toDateString()===now.toDateString()?'今天':date.toDateString()===yesterday.toDateString()?'昨天':(date.getMonth()+1)+' 月 '+date.getDate()+' 日';};

// One route state object shared by the shell and every page.
export const state={view:'integration',source:'',q:'',sessions:[],cursor:null,groups:[],group:null,summary:null,epoch:0,groupsLoaded:false,searchHits:[],searchError:null,catalogLoading:false,native:null,events:[],eventCursor:null,linkedEvent:null,settingsFocus:null,groupsError:null,overview:null,overviewError:null,hideTemporaryProjects:localStorage.getItem('sessora-hide-temporary')!=='false'};

let api={rpc:async()=>{throw new Error('界面尚未就绪');},run:action=>action(),navigate:()=>{},syncRoute:()=>{}};
export const configure=next=>Object.assign(api,next);
export const rpc=(method,params={})=>api.rpc(method,params);
export const run=action=>api.run(action);
export const navigate=(view,options)=>api.navigate(view,options);
export const syncRoute=()=>api.syncRoute();

export function node(tag,attrs={},...children){
  const element=document.createElement(tag);
  for(const [key,value] of Object.entries(attrs)){
    if(key.startsWith('on'))element.addEventListener(key.slice(2).toLowerCase(),value);
    else if(key==='class')element.className=value;
    else if(key==='text')element.textContent=value;
    else if(key==='html')element.innerHTML=value;
    else if(value!==undefined&&value!==null)element.setAttribute(key,String(value));
  }
  for(const child of children.flat(Infinity)){if(child!==undefined&&child!==null)element.append(child instanceof Node?child:document.createTextNode(String(child)));}
  return element;
}
export function setText(element,value){if(element&&element.textContent!==value)element.textContent=value;}

const PATHS={
  search:['M14 14l4 4M15 9a6 6 0 1 1-12 0 6 6 0 0 1 12 0'],
  chevron:['m6 8 4 4 4-4'],
  arrow:['M4 10h12M12 6l4 4-4 4'],
  filter:['M3 5h14M6 10h8M8 15h4'],
  check:['m4 10 4 4 8-8'],
  back:['m12 5-5 5 5 5'],
  plus:['M10 4v12M4 10h12'],
  folder:['M2 5h6l2 2h8v10H2zM2 7V4h6l2 3'],
  empty:['M4 3h12a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1ZM11 3v14'],
  link:['M9 8 11 6a4 4 0 0 1 6 6l-2 2M11 12l-2 2a4 4 0 0 1-6-6l2-2M8 12l4-4'],
  copy:['M7 7h9v9H7zM4 13V4h9'],
  close:['m5 5 10 10M15 5 5 15'],
  gear:['M4 7h5m4 0h7M4 17h9m4 0h3M9 4h4v6H9zM13 14h4v6h-4z'],
  help:['M10 17a7 7 0 1 0 0-14 7 7 0 0 0 0 14ZM8 8a2 2 0 1 1 3 1.7c-.6.4-1 .9-1 1.6M10 14.5v.01'],
  sync:['M4 10a6 6 0 0 1 10-4l2 2M16 10a6 6 0 0 1-10 4l-2-2M16 4v4h-4M4 16v-4h4'],
  dot:['M10 16a6 6 0 1 0 0-12 6 6 0 0 0 0 12Z'],
  terminal:['m4 6 4 4-4 4M11 15h5'],
  file:['M5 2h6l4 4v12H5zM11 2v4h4'],
  external:['M12 4h4v4M16 4l-6 6M8 5H5v10h10v-3']
};
export function icon(kind){
  const svg=document.createElementNS('http://www.w3.org/2000/svg','svg');
  svg.setAttribute('viewBox','0 0 20 20');svg.setAttribute('aria-hidden','true');
  for(const d of PATHS[kind]||PATHS.folder){const path=document.createElementNS(svg.namespaceURI,'path');path.setAttribute('d',d);svg.append(path);}
  return svg;
}
export function badge(source){const kind=harness(source);return node('span',{class:'badge '+kind},names[source]||names[kind]||source||'来源未知');}
export function button(text,action,kind=''){
  const element=node('button',{class:('button '+(kind||'')).trim(),type:'button'},text);
  element.addEventListener('click',()=>{if(document.activeElement!==element)element.focus({preventScroll:true});run(action);});
  return element;
}
// A visible text action: reads as a link, behaves as a button.
export function linkButton(text,action,attrs={}){
  const element=node('button',{class:'link-action',type:'button',...attrs},text);
  element.addEventListener('click',()=>{if(document.activeElement!==element)element.focus({preventScroll:true});run(action);});
  return element;
}
export function statusDot(kind){return node('span',{class:'status-dot '+(kind||'none'),'aria-hidden':'true'});}
export function chip(text,tone=''){return node('span',{class:'chip '+(tone||'').trim()},text);}

// A permanent live region announces every message; the toast itself is visual.
// Repeating a message clears first so assistive tech announces it again.
function announce(message){
  const announcer=document.getElementById('live-announcer');
  if(!announcer)return;
  announcer.textContent='';
  clearTimeout(announce.timer);
  announce.timer=setTimeout(()=>{if(announcer.isConnected)announcer.textContent=String(message);},40);
}
export function toast(message){
  const text=String(message);
  const dialog=document.getElementById('dialog');
  if(dialog?.open){
    let line=dialog.querySelector('.dialog-feedback');
    if(!line){line=node('p',{class:'dialog-feedback'});document.getElementById('dialog-body')?.prepend(line);}
    setText(line,text);announce(text);clearTimeout(toast.dialogTimer);toast.dialogTimer=setTimeout(()=>line.remove(),6500);
    return;
  }
  const element=document.getElementById('toast');
  if(!element)return;
  element.textContent=text;element.hidden=false;announce(text);clearTimeout(toast.timer);toast.timer=setTimeout(()=>element.hidden=true,5200);
}
// Safari does not move focus to a button when it is clicked with the mouse;
// focus it ourselves so action feedback and focus restoration stay predictable.
document.addEventListener('click',event=>{
  const control=event.target instanceof Element?event.target.closest('button,a,summary,[role="button"]'):null;
  if(!control||control.hasAttribute('disabled')||control.classList.contains('skip-link'))return;
  if(document.getElementById('dialog')?.open)return;
  if(document.activeElement!==control)control.focus({preventScroll:true});
});

const skipLink=document.querySelector('.skip-link');
skipLink?.addEventListener('click',event=>{
  event.preventDefault();
  document.getElementById('workspace')?.focus({preventScroll:true});
});

// Native <dialog> keeps the page inert but lets Tab escape to <body> at the
// edges; wrap focus inside so keyboard users never lose the dialog.
function dialogFocusables(){
  const dialog=document.getElementById('dialog');
  if(!dialog?.open)return [];
  return [...dialog.querySelectorAll('button:not([disabled]),input:not([disabled]):not([type=hidden]),select:not([disabled]),textarea:not([disabled]),a[href],[tabindex]:not([tabindex="-1"])')].filter(element=>element.getClientRects().length);
}
document.addEventListener('keydown',event=>{
  const dialog=document.getElementById('dialog');
  if(!dialog?.open||event.isComposing)return;
  // Close explicitly: some inputs swallow Escape before the native cancel event.
  if(event.key==='Escape'){event.preventDefault();dialog.close();return;}
  if(event.key!=='Tab')return;
  const items=dialogFocusables();
  if(!items.length){event.preventDefault();document.getElementById('dialog-title')?.focus({preventScroll:true});return;}
  const first=items[0],last=items[items.length-1],active=document.activeElement;
  if(!dialog.contains(active)){event.preventDefault();(event.shiftKey?last:first).focus({preventScroll:true});return;}
  if(event.shiftKey&&active===first){event.preventDefault();last.focus({preventScroll:true});}
  else if(!event.shiftKey&&active===last){event.preventDefault();first.focus({preventScroll:true});}
});

// Async actions disable their own trigger; restore it when focus fell to <body>.
export function restoreFocus(element){
  if(!element?.isConnected)return;
  const active=document.activeElement;
  // Only keep focus when the user is on another real control; WebKit can report
  // a detached node, <html>, <body> or a non-interactive container instead.
  const interactive=Boolean(active&&active!==document.body&&active!==document.documentElement&&active.isConnected&&active.matches?.('a[href],button:not([disabled]),input,select,textarea,summary,[tabindex]:not([tabindex="-1"]),[contenteditable="true"]'));
  if(!interactive)element.focus({preventScroll:true});
}

export function openDialog(title,content,focusTarget){
  const dialog=document.getElementById('dialog');
  document.getElementById('dialog-title').textContent=title;
  document.getElementById('dialog-body').replaceChildren(content);
  if(!dialog.open)dialog.showModal();
  requestAnimationFrame(()=>{
    if(!dialog.open)return;
    const target=focusTarget||document.getElementById('dialog-body').querySelector('[data-autofocus],input:not([type=hidden]):not([disabled]),select:not([disabled]):not([hidden]),textarea:not([disabled])');
    (target||document.getElementById('dialog-title')).focus({preventScroll:true});
  });
}
export function closeDialog(){document.getElementById('dialog')?.close();}
export function field(label,input,hint){
  const id='field-'+(field.count=(field.count||0)+1);
  input.id=id;if(!input.name)input.name=id;if(!input.autocomplete)input.autocomplete='off';
  if(hint)input.setAttribute('aria-describedby',id+'-hint');
  return node('div',{class:'form-field'},node('label',{for:id},label),input,hint?node('span',{class:'hint',id:id+'-hint'},hint):null);
}
const USER_ERROR_MESSAGES={NOT_FOUND:'没有找到对应的内容，可能已被移除。',FORBIDDEN:'当前浏览器没有执行这个操作的权限。',INVALID_PARAMS:'填写内容不完整或格式不正确。',CONFLICT:'内容已在其他窗口更新，请刷新后重试。',UNAVAILABLE:'会话中心暂时不可用，请稍后重试。',TIMEOUT:'操作超时，请重试。',NETWORK:'网络连接中断，请检查本机连接后重试。',RATE_LIMITED:'操作太频繁，请稍后再试。'};
export function errorText(error){
  const raw=String(error?.message||'');
  if(/[一-鿿]/.test(raw))return raw;
  return USER_ERROR_MESSAGES[error?.code]||USER_ERROR_MESSAGES[error?.name]||raw||'操作没有完成，请稍后重试。';
}
export function formSubmit(form,action){
  form.noValidate=true;
  form.addEventListener('input',event=>{
    const field=event.target.closest?.('[aria-invalid="true"]');
    if(field){field.removeAttribute('aria-invalid');if(field.getAttribute('aria-describedby')==='form-error-live')field.removeAttribute('aria-describedby');form.querySelector('.form-error')?.remove();}
  },{passive:true});
  form.addEventListener('submit',async event=>{
    event.preventDefault();
    const blank=[...form.querySelectorAll('[required]')].filter(element=>!String(element.value||'').trim());
    if(blank.length){
      const first=blank[0];
      const label=form.querySelector('label[for="'+CSS.escape(first.id)+'"]')?.textContent?.trim()||first.getAttribute('aria-label')||'必填项';
      for(const element of blank)element.setAttribute('aria-invalid','true');
      form.querySelector('.form-error')?.remove();
      const error=node('p',{class:'form-error',role:'alert',id:'form-error-live'},'请填写「'+label+'」。');
      form.append(error);first.setAttribute('aria-describedby',error.id);first.focus();
      return;
    }
    const submit=form.querySelector('[type=submit]');
    if(!submit||submit.disabled)return;
    const label=submit.textContent;submit.disabled=true;submit.textContent='正在保存…';form.setAttribute('aria-busy','true');form.querySelector('.form-error')?.remove();
    try{await action();}
    catch(error){
      const service=['UNAVAILABLE','TIMEOUT','NETWORK','RATE_LIMITED'].includes(error.code);
      const chinese=/[一-鿿]/.test(error.message||'');
      const friendly=USER_ERROR_MESSAGES[error.code]||(/UNIQUE constraint failed|FOREIGN KEY constraint failed/.test(error.message||'')?'这段内容已经存在或关联已失效，请刷新后重试。':null);
      const plain=errorText(error);
      const message=node('p',{class:'form-error',role:'alert',tabindex:'-1'},chinese?error.message:friendly||(service?plain:plain+' 请检查填写内容后重试。'));
      form.append(message);message.focus();
    }finally{
      submit.disabled=false;submit.textContent=label;form.removeAttribute('aria-busy');
      // Disabling the focused submit leaves focus on <body>; put it back so a
      // keyboard user stays inside the dialog or form after the result lands.
      if(submit.isConnected&&form.contains(submit)&&(!document.activeElement||document.activeElement===document.body))submit.focus({preventScroll:true});
    }
  });
}
export function empty(title,description,action){
  return node('div',{class:'empty'},node('div',{class:'empty-symbol','aria-hidden':'true'},icon('empty')),node('h2',{},title),node('p',{},description),action);
}
export function retryPanel(title,error,action){
  const retry=node('button',{class:'button primary',type:'button'},'重试读取');
  retry.addEventListener('click',async()=>{
    retry.disabled=true;
    try{await run(action);}
    finally{
      // After a successful retry the panel is gone; move focus somewhere useful
      // instead of letting it fall back to <body>.
      if(!retry.isConnected)document.getElementById('page-title')?.focus({preventScroll:true});
      else retry.disabled=false;
    }
  });
  return node('div',{class:'empty read-error'},node('h2',{},title),node('p',{role:'alert'},errorText(error)),retry);
}
export async function copyText(value,success='已复制'){
  try{await navigator.clipboard.writeText(value);toast(success);return true;}
  catch{toast('浏览器未允许复制，请再点一次或手动选择文本。');return false;}
}
export function setHeading(title,description=''){
  setText(document.getElementById('page-title'),title);
  setText(document.getElementById('page-description'),description);
}
const HIDDEN_PROJECTS_KEY='sessora-hidden-projects';
export function hiddenProjectKeys(){
  try{
    const list=JSON.parse(localStorage.getItem(HIDDEN_PROJECTS_KEY)||'[]');
    return new Set(Array.isArray(list)?list.filter(item=>typeof item==='string'&&item):[]);
  }catch{return new Set();}
}
export function isProjectHidden(key){return Boolean(key)&&hiddenProjectKeys().has(key);}
export function setProjectHidden(key,hidden){
  if(!key)return [];
  const next=hiddenProjectKeys();
  if(hidden)next.add(key);else next.delete(key);
  const serialized=[...next];
  try{localStorage.setItem(HIDDEN_PROJECTS_KEY,JSON.stringify(serialized));}catch{/* optional preference */}
  return serialized;
}
export function hasProjectDirectory(group){return Boolean(group?.project_id||(typeof group?.path==='string'&&group.path.trim()));}
export function isTemporaryProject(path){
  return typeof path==='string'&&(
    /^(?:\/private)?\/(?:tmp|var\/folders)(?:\/|$)/.test(path)||
    /(?:^|[\\/])\.zcode[\\/]workspace[\\/]draft-[^\\/]+(?:[\\/]|$)/.test(path)
  );
}
export function projectLabel(group){
  const p=typeof group?.path==='string'?group.path:'';
  const draft=/(?:^|[\\/])\.zcode[\\/]workspace[\\/](draft-[^\\/]+)(?:[\\/]|$)/.exec(p);
  if(draft)return 'ZCode 草稿 · '+(group?.name||draft[1]);
  return group?.name||group?.path||'未命名项目';
}

export async function loadGroups(){
  try{
    const result=await rpc('sessions.groups',{limit:100});
    state.groups=result.groups||[];state.groupsLoaded=true;state.groupsError=null;
  }catch(error){state.groupsLoaded=true;state.groupsError=error;throw error;}
  if(state.group){
    const previous=state.group;
    state.group=state.groups.find(group=>group.key===previous.key)||state.groups.find(group=>group.directories?.includes(previous.path))||null;
  }
  return state.groups;
}
