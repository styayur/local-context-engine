// From repo root. Install dependencies under target/clients and target/tokens.
import {Client} from "../target/clients/node_modules/@modelcontextprotocol/sdk/dist/esm/client/index.js";
import {StdioClientTransport} from "../target/clients/node_modules/@modelcontextprotocol/sdk/dist/esm/client/stdio.js";
import {getEncoding} from "../target/tokens/node_modules/js-tiktoken/dist/index.js";
import {mkdtempSync,mkdirSync,writeFileSync,readFileSync,rmSync} from "node:fs";
import {resolve,join,basename} from "node:path";
import {tmpdir} from "node:os";
import {createHash} from "node:crypto";
import {execFileSync} from "node:child_process";
import assert from "node:assert/strict";

const recursive=!process.argv.includes("--bare");
const binary=resolve(process.argv[2]);
const encoder=getEncoding("o200k_base");
const temp=mkdtempSync(join(tmpdir(),"amcb-policy-"));
const root=join(temp,"data");
const config=join(temp,"LocalContextEngine");
mkdirSync(root);
mkdirSync(config);
writeFileSync(join(config,"settings.json"),JSON.stringify({contentRoots:[root],indexedDrives:[]}));
const tasks=Array.from({length:100},(_,i)=>{
 const label=String(i).padStart(3,"0");
 const project=join(root,"project"+String(i%10).padStart(2,"0"));
 const file="unit"+label+".rs";
 const term="diagnostic"+label;
 const line="fn "+term+"() -> u32 { "+(347*i+23)+" }";
 mkdirSync(project,{recursive:true});
 const path=join(project,file);
 writeFileSync(path,Array.from({length:32},(_,j)=>j===i%32?line:"// sample context line "+j).join("\n"));
 return {i,path,file,term,line};
});
const clients=[];
const report={recursive,revision:execFileSync("git",["rev-parse","HEAD"],{encoding:"utf8"}).trim(),
 binary_sha256:createHash("sha256").update(readFileSync(binary)).digest("hex"),
 started:new Date().toISOString(),tokenizer:"js-tiktoken 1.0.21 o200k_base",fixture:"100 files of 32 lines across 10 projects",
 sdk:"1.32.3",baseline:"Filesystem MCP 1.0.0",samples:[]};
try {
 for(const [command,args] of [[process.execPath,[resolve("target/clients/node_modules/@modelcontextprotocol/server-filesystem/dist/index.js"),root]],[binary,[]]]){
  const client=new Client({name:"fixed-policy",version:"1.0.0"});
  await client.connect(new StdioClientTransport({command,args,env:{LOCALAPPDATA:temp}}));
  clients.push(client);
  await client.listTools();
 }
 // Input is a unique basename plus identifier. Return absolute path and entire declaration.
 for(const task of tasks){
  for(const idx of [task.i%2,1-task.i%2]){
   const exchanges=[];
   const call=async(name,args)=>{
    const request={name,arguments:args};
    const result=await clients[idx].callTool(request);
    const text=result.content.map(x=>x.text).join("\n");
    exchanges.push([JSON.stringify(request),text]);
    if(result.isError) throw new Error("tool failure");
    return {text,structured:result.structuredContent};
   };
   const start=performance.now();
   let file,line;
   if(idx){
    const result=await call("search_content",{query:task.term,extension:"rs",limit:10});
    const match=result.structured.results.find(row=>basename(row.path)===task.file);
    file=match?.path;
    line=match?.snippet.trim();
   }else{
    const result=await call("search_files",{path:root,pattern:recursive?"**/"+task.file:task.file});
    file=result.text.split(/\r?\n/).find(s=>basename(s)===task.file);
    if(file && file===task.path){
      const doc=await call("read_text_file",{path:file});
      line=doc.text.split(/\r?\n/).find(s=>s.includes(task.term));
    }
   }
   const ms=performance.now()-start;
   const tokens=n=>exchanges.reduce((s,x)=>s+encoder.encode(x[n]).length,0);
   report.samples.push({i:task.i,server:idx?"AnamaAura":"Filesystem MCP",hit:file===task.path&&line===task.line,ms,calls:exchanges.length,input:tokens(0),output:tokens(1)});
  }
 }
} finally {
 writeFileSync(process.argv[3],JSON.stringify(report,null,2)+"\n",{flag:"wx"});
 for(const client of clients)await client.close();
 rmSync(temp,{recursive:true});
}
for(const server of ["AnamaAura","Filesystem MCP"]){
 const rows=report.samples.filter(x=>x.server===server);
 const sum=field=>rows.reduce((s,r)=>s+Number(r[field]),0);
 console.log(server,Object.fromEntries(["hit","calls","input","output","ms"].map(k=>[k,sum(k)])));
}
assert.equal(report.samples.length,200);
assert(report.samples.every(x=>x.hit));
