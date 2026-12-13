// This harness runs only code emitted from the four trusted fixtures.
import {writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import assert from 'node:assert/strict';
import {temporary,command} from './native.mjs';
import {emit} from './emit.mjs';

export async function extraTargets(ir,cases,expected){
  await temporary(async dir=>{
    const source=target=>emit(ir,target).code;
    for(const [language,ext] of [['javascript','js'],['typescript','ts']]){
      const file='run.'+ext;
      await writeFile(join(dir,file),source(language)+'\nconsole.log(JSON.stringify('+JSON.stringify(cases)+'.map(solve)));\n');
      assert.deepEqual(JSON.parse(await command(dir,process.execPath,[file])),expected,language);
    }
    for(const [language,compiler] of [['c','gcc'],['cpp','g++']]){
      const file='run.'+language,exe=join(dir,process.platform==='win32'?'check.exe':'check');
      const calls=cases.map(xs=>{
        const values=xs.join(',');
        const args=language==='c'?'(const int32_t[]){'+(values||0)+'}, '+xs.length:'{'+values+'}';
        return 'printf("%lld\\n", (long long)solve('+args+'));';
      });
      await writeFile(join(dir,file),'#include <stdio.h>\n'+source(language)+'int main(void){\n'+calls.join('\n')+'\nreturn 0; }');
      await command(dir,compiler,[file,'-o',exe]);
      assert.deepEqual((await command(dir,exe,[])).split(/\s+/).map(Number),expected,language);
    }
    await writeFile(join(dir,'Check.csproj'),'<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net10.0</TargetFramework><NuGetAudit>false</NuGetAudit></PropertyGroup></Project>');
    const calls=cases.map(xs=>'System.Console.WriteLine(IronProgram.Solve(new long[]{'+xs.join(',')+'}));');
    await writeFile(join(dir,'Check.cs'),source('csharp')+'class Check { static void Main(){\n'+calls.join('\n')+'\n}}');
    const env={DOTNET_NOLOGO:'1',DOTNET_CLI_TELEMETRY_OPTOUT:'1'};
    await command(dir,'dotnet',['build','--nologo','-v:q'],90000,env);
    assert.deepEqual((await command(dir,'dotnet',['bin/Debug/net10.0/Check.dll'],30000,env)).split(/\s+/).map(Number),expected,'csharp');
  });
}
