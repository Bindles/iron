// The only executable tokens come from the checked IR. Original source is
// kept for diagnostics and is never interpolated into a native compilation.
export function emit(ir,target){
  if(ir.version===2)throw Error('This UP program uses interpreter-only types. Use the trace or IR view.');
  const up=target==='up';
  const rust=target==='rust',py=target==='python',go=target==='go',plan=target==='pseudo',rb=target==='ruby';
  if(!(rust||py||go||plan||rb||up))throw Error('Unknown target');
  const lines=[],mapping=[];
  const id=name=>plan||rb||up?name:'v_'+name;
  const input=id(ir.input);
  const end=plan?'END':rb||up?'end':'}';
  function line(depth,text,node){
    lines.push('  '.repeat(depth)+text);
    mapping.push({line:lines.length,source:node.line,id:node.id||0});
  }
  function expr(e){
    if(up&&['length','sum'].includes(e.op))return e.op+'('+input+')';
    if(e.op==='int')return rust?'('+e.value+'i32)':go?'int64('+e.value+')':String(e.value);
    if(e.op==='get')return id(e.name);
    if(e.op==='length')return rust?'('+input+'.len() as i32)':go?'int64(len('+input+'))':py?'len('+input+')':input+'.length';
    if(e.op==='sum')return rust?input+'.iter().copied().try_fold(0i32, i32::checked_add)?':go?'totalOf('+input+')':py?'sum('+input+')':input+'.sum';
    const left=expr(e.left),right=expr(e.right);
    const method={'+':'checked_add','-':'checked_sub','*':'checked_mul'}[e.op];
    return rust&&method?'('+left+').'+method+'('+right+')?':'('+left+' '+e.op+' '+right+')';
  }
  if(go){
    line(0,'package main',ir);
    if(JSON.stringify(ir.body).includes('"op":"sum"'))line(0,'func totalOf(xs []int64) int64 { var total int64; for _, v := range xs { total += v }; return total }',ir);
  }
  line(0,up?'fn '+ir.name+'('+input+': [i32]) -> i32':plan?'FUNCTION '+ir.name+'('+input+')':rb?'def '+ir.name+'('+input+')':py?'def solve('+input+'):':go?'func solve('+input+' []int64) int64 {':'pub fn solve('+input+': &[i32]) -> Option<i32> {',ir);
  function visit(body,d){
    for(const n of body){
      if(n.op==='set'){
        const key=id(n.name);
        const prefix=up?(n.declare?'let ':'set '):plan?'SET ':rust&&n.declare?'let mut ':'';
        line(d,prefix+key+(go&&n.declare?' := ':' = ')+expr(n.value)+(rust?';':''),n);
        if(go&&n.declare)line(d,'_ = '+key,n);
      }else if(n.op==='return'){
        const out=expr(n.value);
        line(d,plan?'RETURN '+out:rust?'Some('+out+')':'return '+out,n);
      }else {
        if(n.op==='each'){
          const item=id(n.item);
          line(d,plan?'FOR EACH '+item+' IN '+input:rb?input+'.each do |'+item+'|':go?'for _, '+item+' := range '+input+' {':'for '+(rust?'&':'')+item+' in '+input+(up?'':py?':':' {'),n);
          if(go)line(d+1,'_ = '+item,n);
        }else line(d,(plan?'IF ':'if ')+expr(n.test)+(py?':':go||rust?' {':''),n);
        visit(n.body,d+1);
        if(!py)line(d,end,n);
      }
    }
  }
  visit(ir.body,1);
  if(!py)line(0,end,ir.body.at(-1));
  return {code:lines.join('\n')+'\n',mapping};
}

export function rustApp(code){
  return '#![allow(unused_parens,unused_mut)]\n'+code+`
fn main() {
    let xs: Result<Vec<i32>, _> = std::env::args().skip(1).take(1025).map(|s| s.parse()).collect();
    let result = xs.ok().filter(|xs| xs.len() <= 1024).and_then(|xs| solve(&xs));
    match result {
        Some(n) => println!("{}", n),
        None => {
            eprintln!("Expected at most 1024 signed integers and an in-range total.");
            std::process::exit(2);
        }
    }
}
`;
}
