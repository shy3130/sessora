// Keeps the verification commands and UI-audit counts in the docs in sync with
// the code. Run from `pnpm check`.
import {readFileSync} from 'node:fs';
import {join} from 'node:path';

const root=join(import.meta.dirname,'..');
const read=(file:string)=>readFileSync(join(root,file),'utf8');
const failures:string[]=[];
const check=(condition:boolean,message:string)=>{if(!condition)failures.push(message);};

const audit=read('scripts/audit-ui.ts');
const allStates=(audit.match(/\{name:'[a-z0-9-]+'/g)||[]).length;
const firstRunStates=(audit.match(/\{name:'first-run-[a-z0-9-]+'/g)||[]).length;
const normalStates=allStates-firstRunStates;
check(normalStates>0&&firstRunStates>0,'could not count audit states');

const readme=read('README.md');
const implementation=read('docs/IMPLEMENTATION.md');
const checkedIn=[['README.md',readme],['docs/IMPLEMENTATION.md',implementation]] as const;
for(const [file,text] of checkedIn){
  check(text.includes(normalStates+' 个界面状态'),file+' does not mention '+normalStates+' 个界面状态');
  check(text.includes(String(normalStates*4)+' 项'),file+' does not mention '+normalStates*4+' 项');
  check(text.includes(firstRunStates*4+' 项'),file+' does not mention '+firstRunStates*4+' 项 empty-centre checks');
}

const packageJson=JSON.parse(read('package.json'));
const scripts=new Set(Object.keys(packageJson.scripts||{}));
const mentions=new Set([...readme.matchAll(/pnpm ([a-z][\w:-]*)/g)].map(match=>match[1]));
for(const mention of mentions){
  if(mention==='exec'||mention==='dlx')continue;
  check(scripts.has(mention),'README mentions pnpm '+mention+' but package.json has no such script');
}
for(const [file,text] of checkedIn){
  for(const match of text.matchAll(/node (scripts\/[\w-]+\.ts)/g))check(readSafe(match[1]),file+' references missing '+match[1]);
}
function readSafe(file:string){try{read(file);return true;}catch{return false;}}

if(failures.length){
  console.error('doc check failed:\n- '+failures.join('\n- '));
  process.exitCode=1;
}else console.log('doc check OK ('+normalStates+' states × 4 widths, '+firstRunStates*4+' first-run checks, pnpm scripts verified)');
