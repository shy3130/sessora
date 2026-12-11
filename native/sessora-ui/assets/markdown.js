import { Lexer } from '/markdown-parser.js';

// Decode individual entity references, never an HTML fragment from a message.
const entityDecoder=document.createElement('textarea');
function decodeEntities(text){
  return text.replace(/&(?:#\d{1,8}|#x[\da-f]{1,8}|[a-z][\da-z]{1,31});/gi,entity=>{
    entityDecoder.innerHTML=entity;
    return entityDecoder.value;
  });
}
function element(tag,text){
  const result=document.createElement(tag);
  if(text!==undefined)result.textContent=text;
  return result;
}
function safeImage(href){
  try{
    const raw=decodeEntities(href);
    const url=new URL(raw);
    if(['http:','https:'].includes(url.protocol))return {url:url.href,remote:true};
    if(url.protocol==='data:'&&/^data:image\/(?:png|jpe?g|gif|webp);base64,[a-z0-9+/=]+$/i.test(raw)&&raw.length<=200000)return {url:raw,remote:false};
    return null;
  }catch{return null;}
}
function safeLink(href){
  try{
    const url=new URL(decodeEntities(href));
    return ['http:','https:','mailto:'].includes(url.protocol)?url.href:null;
  }catch{return null;}
}
const languageLabels={js:'JavaScript',javascript:'JavaScript',ts:'TypeScript',typescript:'TypeScript',jsx:'JSX',tsx:'TSX',json:'JSON',sh:'Shell',bash:'Shell',shell:'Shell',zsh:'Shell',py:'Python',python:'Python',html:'HTML',css:'CSS',scss:'CSS',md:'Markdown',markdown:'Markdown',yaml:'YAML',yml:'YAML',sql:'SQL',go:'Go',rust:'Rust',java:'Java',c:'C',cpp:'C++',csharp:'C#',toml:'TOML',diff:'Diff',text:'文本',txt:'文本'};
function codeBlock(token){
  const code=element('code',token.text),pre=element('pre');
  const language=(token.lang||'').match(/^[\w#+.-]+/)?.[0]||'';
  pre.tabIndex=0;pre.setAttribute('role','region');pre.setAttribute('aria-label',language?language+' 代码块':'代码块，可横向滚动');
  pre.append(code);
  if(language)code.className='language-'+language;
  const copy=element('button','复制');copy.type='button';copy.className='md-copy';copy.setAttribute('aria-label','复制代码');
  const status=element('span');status.className='md-copy-status';status.setAttribute('role','status');
  const clearStatus=()=>{clearTimeout(status.timer);status.timer=setTimeout(()=>{if(!status.isConnected)return;status.textContent='';delete status.dataset.state;},2600);};
  copy.addEventListener('click',async()=>{
    copy.disabled=true;
    try{await navigator.clipboard.writeText(token.text);status.textContent='已复制';status.dataset.state='success';}
    catch{status.textContent='复制未完成，可选中代码手动复制。';status.dataset.state='error';}
    finally{copy.disabled=false;clearStatus();}
  });
  const header=element('div');header.className='md-code-head';
  const label=element('span',language?(languageLabels[language.toLowerCase()]||language):'代码');
  if(language)label.title=language;
  header.append(label,status,copy);
  const block=element('div');block.className='md-code';block.append(header,pre);return block;
}
function table(token,depth){
  const result=element('table'),head=element('thead'),body=element('tbody');
  function row(cells,tag){
    const line=element('tr');
    cells.forEach((cell,index)=>{
      const column=element(tag);if(tag==='th')column.scope='col';
      const align=token.align[index];if(['left','center','right'].includes(align))column.className='md-align-'+align;
      appendTokens(column,cell.tokens,depth+1);line.append(column);
    });
    return line;
  }
  head.append(row(token.header,'th'));body.append(...token.rows.map(cells=>row(cells,'td')));result.append(head,body);
  const scroll=element('div');scroll.className='md-table';scroll.tabIndex=0;scroll.setAttribute('role','region');scroll.setAttribute('aria-label','表格，可横向滚动');scroll.append(result);return scroll;
}
function appendTokens(parent,tokens,depth=0){
  // The parser handles syntax. Only these known elements reach the live document.
  if(depth>100){parent.append(document.createTextNode(tokens.map(token=>token.raw||token.text||'').join('')));return;}
  for(const token of tokens){
    let child;
    switch(token.type){
      case 'space': case 'def': continue;
      case 'text':
        if(token.tokens){appendTokens(parent,token.tokens,depth+1);continue;}
        parent.append(document.createTextNode(decodeEntities(token.text)));continue;
      case 'escape': parent.append(document.createTextNode(token.text));continue;
      case 'html':
        child=element(token.block?'pre':'span',token.text);child.className='md-literal';break;
      case 'paragraph': child=element('p');appendTokens(child,token.tokens,depth+1);break;
      // The app page owns h1; a document heading never competes with it.
      case 'heading': child=element('h'+Math.min(6,token.depth+1));appendTokens(child,token.tokens,depth+1);break;
      case 'strong': case 'em': case 'del':
        child=element(token.type);appendTokens(child,token.tokens,depth+1);break;
      case 'codespan': child=element('code',token.text);break;
      case 'br': child=element('br');break;
      case 'hr': child=element('hr');break;
      case 'blockquote': child=element('blockquote');appendTokens(child,token.tokens,depth+1);break;
      case 'list':
        child=element(token.ordered?'ol':'ul');
        if(token.ordered&&Number.isSafeInteger(token.start))child.start=token.start;
        for(const item of token.items){
          const li=element('li');if(item.task)li.className='md-task';appendTokens(li,item.tokens,depth+1);child.append(li);
        }
        break;
      case 'checkbox':
        child=element('input');child.type='checkbox';child.checked=token.checked;child.disabled=true;child.setAttribute('aria-label',token.checked?'已完成':'未完成');break;
      case 'table': child=table(token,depth);break;
      case 'code': child=codeBlock(token);break;
      case 'link': {
        const href=safeLink(token.href);
        child=element(href?'a':'span');
        if(href){child.href=href;child.target='_blank';child.rel='noopener noreferrer';child.referrerPolicy='no-referrer';}
        if(token.title)child.title=decodeEntities(token.title);else if(!href)child.title=decodeEntities(token.href);
        if(token.tokens)appendTokens(child,token.tokens,depth+1);else child.append(document.createTextNode(decodeEntities(token.text||'')));
        break;
      }
      case 'image': {
        const image=safeImage(token.href),alt=decodeEntities(token.text||'图片');
        if(image&&!image.remote){
          const media=element('img');
          media.src=image.url;media.alt=alt;media.loading='lazy';media.className='md-image-media';
          if(token.title)media.title=decodeEntities(token.title);
          child=element('div');child.className='md-image';child.append(media);
        }else if(image){
          const card=element('div');card.className='md-image-card';
          const label=element('span');label.className='md-image-label';label.textContent='图片';
          const note=element('p');note.className='md-image-alt';note.textContent=alt;
          const link=element('a');link.href=image.url;link.target='_blank';link.rel='noopener noreferrer';link.referrerPolicy='no-referrer';link.textContent='在新标签打开图片';
          card.append(label,note,link);
          child=element('div');child.className='md-image';child.append(card);
        }else{
          child=element('span');child.className='md-image-inert';child.textContent='图片 · '+alt;
        }
        break;
      }
      default: child=document.createTextNode(token.raw||token.text||'');
    }
    parent.append(child);
  }
}
export function renderMarkdown(container,text){
  const fragment=document.createDocumentFragment();
  try{
    appendTokens(fragment,Lexer.lex(text,{gfm:true,breaks:true}));
    container.classList.add('markdown-body');container.replaceChildren(fragment);
  }catch{
    container.classList.remove('markdown-body');container.textContent=text;
  }
}
export function markdown(text,className='message-body'){
  const container=element('div');container.className=className;renderMarkdown(container,text);return container;
}
