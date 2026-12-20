// Uses an isolated npm prefix. Run from repository root on Windows.
import {Client} from "../target/clients/node_modules/@modelcontextprotocol/sdk/dist/esm/client/index.js";
import {StdioClientTransport} from "../target/clients/node_modules/@modelcontextprotocol/sdk/dist/esm/client/stdio.js";
import {mkdtempSync, mkdirSync, writeFileSync, rmSync} from "node:fs";
import {resolve,join} from "node:path";
import {tmpdir} from "node:os";
import {execFileSync} from "node:child_process";
import assert from "node:assert/strict";

const home=mkdtempSync(join(tmpdir(),"amcb-sdk-"));
const corpus=join(home,"data");
mkdirSync(corpus);
mkdirSync(join(home,"LocalContextEngine"));
writeFileSync(join(home,"LocalContextEngine","settings.json"),JSON.stringify({contentRoots:[corpus]}));
const names=Array.from({length:20},(_,n)=>"demo"+String(n).padStart(2,"0")+".rs");
for(const name of names)writeFileSync(join(corpus,name),"// "+name);
const evidence={revision:execFileSync("git",["rev-parse","HEAD"],{encoding:"utf8"}).trim(),sdk:"1.32.3",results:[]};
try{
 for(const [server,command,args] of [
    ["AnamaAura",resolve(process.argv[2]),[]],
    ["Filesystem MCP 1.0.0",process.execPath,[resolve("target/clients/node_modules/@modelcontextprotocol/server-filesystem/dist/index.js"),corpus]]
 ]){
   const client=new Client({name:"amcb-legacy-sdk",version:"1.0.0"});
   try {
     await client.connect(new StdioClientTransport({command,args,env:{LOCALAPPDATA:home}}));
     const tools=(await client.listTools()).tools;
     const aura=server==="AnamaAura";
     const query=aura?"search":"search_files";
     assert(tools.find(t=>t.name===query));
     if(aura){
        const res=await client.callTool({name:"compile_query",arguments:{query:"最近的 pdf"}});
        assert.match(res.structuredContent.dsl,/ext:pdf/);
     }
     for(const file of names){
       const start=performance.now();
       const result=await client.callTool({name:query,arguments:aura?{query:file,kind:"file"}:{path:corpus,pattern:file}});
       const ms=performance.now()-start;
       const expected=join(corpus,file);
       const hit=!result.isError && (aura?result.structuredContent.results.some(row=>row.path===expected):result.content[0].text.includes(expected));
       evidence.results.push({server,file,hit,ms,bytes:Buffer.byteLength(JSON.stringify(result))});
     }
   }finally{await client.close()}
 }
}finally{
 writeFileSync(process.argv[3],JSON.stringify(evidence,null,2),{flag:"wx"});
 rmSync(home,{recursive:true});
}
assert(evidence.results.every(x=>x.hit));
