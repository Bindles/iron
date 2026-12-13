import {parseUp} from './up.mjs';
import {command,temporary,rustDiagnostic} from './native.mjs';
import {writeFile} from 'node:fs/promises';
import {join} from 'node:path';

// Diagnostic-only lowering for an owned vector returned through one binding.
// The rejected form is compiled for diagnostics and is never executed.
export async function explainOwnership(source){
  let issue;
  try{parseUp(source);}catch(error){
    if(error.detail?.code!=='BORROW')throw error;
    issue=error.detail;
  }
  const rows=source.split(/\r?\n/).map((s,i)=>({text:s.split('#')[0].trim(),source:i+1})).filter(r=>r.text);
  const arg=rows[0]?.text.match(/^fn \w+\((\w+):\s*\[i32\]\)\s*->\s*\[i32\]$/)?.[1];
  const binding=rows[1]?.text.match(/^let (\w+)\s*=\s*(borrow|copy)\((\w+)\)$/);
  if(rows.length!==4||!arg||!binding||binding[3]!==arg||rows[2].text!=='return '+binding[1]||rows[3].text!=='end')
    throw Error('Native borrow diagnostics support one owned input and a single returned binding.');
  const owned=binding[2]==='copy';
  const native=['fn transfer(xs: Vec<i32>) -> '+(owned?'Vec<i32>':"&'static [i32]")+' {',
    '    let ys = '+(owned?'xs.clone()':'&xs[..]')+';', '    return ys;', '}'].join('\n');
  return temporary(async dir=>{
    await writeFile(join(dir,'main.rs'),native);
    try{
      await command(dir,'rustc',['--crate-type=lib','--error-format=json','main.rs']);
    }catch(error){
      const {detail}=rustDiagnostic(error.stderr,rows);
      if(!issue||detail.rustCode!=='E0515'||detail.line!==issue.line)throw error;
      return {compiled:false,detail:{...issue,rustCode:detail.rustCode,nativeMessage:detail.message},native};
    }
    if(!owned)throw Error('Unexpected successful borrow');
    return {compiled:true,copies:1,native};
  });
}
