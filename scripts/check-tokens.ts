// Static design-token lint: no raw colours, radii or font stacks outside :root.
// Usage: node scripts/check-tokens.ts
import {readdirSync,readFileSync} from 'node:fs';
import {join} from 'node:path';

const directory=join(import.meta.dirname,'../native/sessora-ui/assets');
const files=readdirSync(directory).filter(file=>file.endsWith('.css')).sort();
const radiusToken=/^(?:0|50%|999px|var\(--r-[a-z]+\))$/;
const problems:string[]=[];
for(const file of files){
  const lines=readFileSync(join(directory,file),'utf8').split('\n');
  let inRoot=false,inComment=false;
  lines.forEach((line,index)=>{
    const trimmed=line.trim();
    if(inComment){if(trimmed.includes('*/'))inComment=false;return;}
    if(trimmed.startsWith('/*')){if(!trimmed.includes('*/'))inComment=true;return;}
    if(!inRoot&&/^:root\s*\{/.test(trimmed)){inRoot=true;return;}
    if(inRoot){if(trimmed==='}'||trimmed.endsWith('}'))inRoot=false;return;}
    if(!trimmed)return;
    const location=file+':'+(index+1);
    const colour=trimmed.match(/(#[0-9a-fA-F]{3,8}\b|rgba?\([^)]*\))/);
    if(colour)problems.push(location+' raw colour '+colour[0]+' (use a :root token)');
    const radius=trimmed.match(/border-radius:\s*([^;]+)/);
    if(radius){
      const value=radius[1].replace(/!important/g,'').replace(/[};]/g,'').trim();
      for(const part of value.split(/\s+/))if(part&&!radiusToken.test(part))problems.push(location+' border-radius '+part+' is not a token');
    }
    const family=trimmed.match(/font-family:\s*([^;]+)/);
    if(family&&!/^(?:inherit|var\(--[a-z-]+\))$/.test(family[1].trim()))problems.push(location+' font-family '+family[1].trim()+' is not a token');
  });
}
if(problems.length){
  console.error('design token lint — '+problems.length+' problem(s)');
  for(const problem of problems)console.error('  ✗ '+problem);
  process.exitCode=1;
}else console.log('design token lint OK ('+files.length+' stylesheets)');
