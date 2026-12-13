// Small, deliberately closed surface grammars. The same literal templates
// define the accepted scaffolding and the generated views.
const js={head:'function solve(@) {',local:'let ',each:'for (const % of @) {',length:'@.length',sum:'@.reduce((a, b) => a + b, 0)'};
const long={local:'long ',each:'for (long % : @) {',length:'@.length'};
export const dialects={
  javascript:js,
  typescript:{...js,head:'function solve(@: number[]): number {'},
  c:{before:['#include <stdint.h>','static int64_t totalOf(const int32_t *a, int n) { int64_t s = 0; for (int i = 0; i < n; ++i) s += a[i]; return s; }'],
    head:'int64_t solve(const int32_t *@, int count) {',local:'int64_t ',each:'for (int i = 0; i < count; ++i) {',item:'int64_t % = @[i];',length:'count',sum:'totalOf(@, count)'},
  cpp:{before:['#include <numeric>','#include <vector>'],head:'long long solve(const std::vector<int>& @) {',local:'long long ',each:'for (long long % : @) {',length:'static_cast<long long>(@.size())',sum:'std::accumulate(@.begin(), @.end(), 0LL)'},
  csharp:{...long,before:['using System.Linq;','public static class IronProgram {'],after:['}'],head:'public static long Solve(long[] @) {',each:'foreach (long % in @) {',length:'@.LongLength',sum:'@.Sum()'},
  java:{...long,before:['class IronProgram {'],after:['}'],head:'static long solve(long[] @) {',sum:'java.util.Arrays.stream(@).sum()'},
  kotlin:{head:'fun solve(@: LongArray): Long {',local:'var ',type:': Long',each:'for (% in @) {',length:'@.size.toLong()',sum:'@.sum()',literal:'L',semi:''},
  swift:{head:'func solve(_ @: [Int]) -> Int {',local:'var ',each:'for % in @ {',length:'@.count',sum:'@.reduce(0, +)',semi:''},
  crystal:{head:'def solve(@ : Array(Int64)) : Int64',local:'',each:'@.each do |%|',length:'@.size.to_i64',sum:'@.sum(0_i64)',literal:'_i64',test:'if ?',semi:'',end:'end'},
  lua:{before:['local function totalOf(xs) local s = 0; for _, x in ipairs(xs) do s = s + x end; return s end'],
    head:'function solve(@)',local:'local ',each:'for _, % in ipairs(@) do',length:'#@',sum:'totalOf(@)',test:'if ? then',semi:'',end:'end'},
  elixir:{before:['defmodule IronProgram do'],after:['end'],head:'def solve(@) do',local:'',each:'$ = Enum.reduce(@, $, fn %, $ ->',length:'length(@)',sum:'Enum.sum(@)',test:'$ = if ? do',semi:'',end:'end'}
};
export const languages=['ruby','python','rust','go',...Object.keys(dialects)];
export const extensions={rb:'ruby',plan:'pseudo',up:'up',py:'python',rs:'rust',go:'go',js:'javascript',ts:'typescript',c:'c',cpp:'cpp',cs:'csharp',java:'java',kt:'kotlin',swift:'swift',cr:'crystal',lua:'lua',ex:'elixir',exs:'elixir'};
export function expand(template,input,item='',state=''){
  return template.replaceAll('@',input).replaceAll('%',item).replaceAll('$',state);
}
export function emitDialect(ir,target){
  const d=dialects[target],input='v_'+ir.input,lines=[],mapping=[],locals=[];
  const elixir=target==='elixir';
  const line=(depth,text,node)=>{
    lines.push('  '.repeat(depth)+text);
    mapping.push({line:lines.length,source:node.line,id:node.id||0});
  };
  function expr(e){
    if(e.op==='int')return e.value+(d.literal||'');
    if(e.op==='get')return 'v_'+e.name;
    if(e.op==='length'||e.op==='sum')return expand(d[e.op],input);
    const op=target==='lua'&&e.op==='!='?'~=':e.op;
    return '('+expr(e.left)+' '+op+' '+expr(e.right)+')';
  }
  const semi=d.semi??';',base=d.after?1:0;
  function visit(body,depth){
    for(const node of body){
      const put=text=>line(depth,text,node);
      if(node.op==='set'){
        const key='v_'+node.name;
        if(node.declare)locals.push(key);
        put((node.declare?d.local:'')+key+(node.declare&&d.type||'')+' = '+expr(node.value)+semi);
      }else if(node.op==='return'){
        put((elixir?'':'return ')+expr(node.value)+semi);
      }else{
        const state='{'+locals.join(', ')+'}',each=node.op==='each';
        const fill=text=>expand(text,input,'v_'+node.item,state);
        put(each?fill(d.each):fill(d.test||'if ? {').replace('?',expr(node.test)));
        if(each&&d.item)line(depth+1,fill(d.item),node);
        visit(node.body,depth+1);
        if(elixir){
          line(depth+1,state,node);
          if(!each){put('else');line(depth+1,state,node);}
        }
        put(elixir&&each?'end)':d.end||'}');
      }
    }
  }
  for(const text of d.before||[])line(0,text,ir);
  line(base,expand(d.head,input),ir);
  visit(ir.body,base+1);
  line(base,d.end||'}',ir.body.at(-1));
  for(const text of d.after||[])line(0,text,ir.body.at(-1));
  return {code:lines.join('\n')+'\n',mapping};
}
