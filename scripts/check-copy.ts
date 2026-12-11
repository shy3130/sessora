// Static copy consistency: retired vocabulary and copy-feedback phrasing.
// Usage: node scripts/check-copy.ts
import {readdirSync,readFileSync} from 'node:fs';
import {join} from 'node:path';

const directory=join(import.meta.dirname,'../native/sessora-ui/assets');
const files=readdirSync(directory).filter(file=>/\.(?:js|html)$/.test(file)).sort();
const retired=['交接','工作台','代发','消息队列','复制给其他 AI','复制给其他'];
const problems:string[]=[];
for(const file of files){
  const lines=readFileSync(join(directory,file),'utf8').split('\n');
  lines.forEach((line,index)=>{
    for(const term of retired)if(line.includes(term))problems.push(file+':'+(index+1)+' retired wording "'+term+'"');
    // Copy-success toasts should follow the 已复制… pattern from copyText.
    const copyText=line.match(/copyText\([^,]+,\s*'([^']*)'/g);
    if(copyText)for(const call of copyText){const message=call.match(/'([^']*)'\s*$/)?.[1]||'';if(!message.startsWith('已复制'))problems.push(file+':'+(index+1)+' copy feedback "'+message+'" should start with 已复制');}
    const toastCopy=line.match(/toast\('([^']*已?复制[^']*)'/);
    const failure=/未|无法|失败|不能|不可/.test(toastCopy?.[1]||'');
    if(toastCopy&&!failure&&!toastCopy[1].startsWith('已复制'))problems.push(file+':'+(index+1)+' copy toast "'+toastCopy[1]+'" should start with 已复制');
  });
}
if(problems.length){console.error('copy consistency lint — '+problems.length+' problem(s)');for(const problem of problems)console.error('  ✗ '+problem);process.exitCode=1;}
else console.log('copy consistency lint OK ('+files.length+' files)');
