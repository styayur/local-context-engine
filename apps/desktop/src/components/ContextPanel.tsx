import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Translator } from "../i18n";

interface Entity {
 id:string;
 kind:string;
 name:string;
 path?:string;
 source:string;
 attributes?:Record<string, unknown>;
 line?:number;
 snippet?:string;
}
interface Result {
 results:Array<Entity | {entity:Entity; edge:{kind:string;inferred:boolean}}>;
 observed_ms:number;
 elapsed_ms:number;
 documents:number;
 coverage:{truncated:boolean;unreadable:number};
 next_offset:number|null;
 warnings:string[];
}
export function ContextPanel({query,mode,t}:{query:string;mode:string;t:Translator}) {
 const [selected,select]=useState<Entity|null>(null);
 const [page,setPage]=useState<Result|null>(null);
 const [offset,setOffset]=useState(0);
 const [failed,fail]=useState(false);
 const seq=useRef(0);
 useEffect(()=>{select(null);setOffset(0)},[query,mode]);
 useEffect(()=>{
  const id=++seq.current;
  setPage(null);
  fail(false);
  if(mode==="text"&&!query.trim())return;
  const timer=setTimeout(()=>{
   const method=selected?"get_related_entities":mode==="text"?"search_content":"search";
   const args=selected?{id:selected.id,offset}:mode==="text"?{query,offset}:{kind:mode,query,offset};
   invoke<Result>("machine_context",{method,args}).then(data=>{
    if(id===seq.current)setPage(data)
   }).catch(()=>{if(id===seq.current)fail(true)});
  },250);
  return ()=>{clearTimeout(timer);seq.current++}
 },[mode,query,selected,offset]);
 return <section className="aura-context">
   {selected&&<div className="aura-detail"><button type="button" className="lce-chip" onClick={()=>{select(null);setOffset(0)}}>← {t("aura.back")}</button>
   <h3>{selected.name}</h3><code>{selected.path}</code><p>{selected.source}</p>
   {Object.entries(selected.attributes??{}).map(([k,v])=><span key={k}>{k} · {String(v)} </span>)}</div>}
   {failed?<p role="alert">{t("aura.fail")}</p>:!page?<p>{t(mode==="text"&&!query.trim()?"aura.enter":"aura.busy")}</p>:<>
   <div className="aura-line">{new Date(page.observed_ms).toLocaleTimeString()} · {page.elapsed_ms} ms · {t("aura.docs",{n:page.documents})}
    {(page.coverage.truncated||page.coverage.unreadable>0||page.warnings.length>0)&&<b> · {t("aura.partial")}</b>}</div>
   {page.results.length===0&&<p>{t("aura.empty")}</p>}
   {page.results.map(row=>{
     const item="entity" in row?row.entity:row;
     return <button type="button" className="aura-result" key={item.id??item.path} disabled={!item.id} onClick={()=>{select(item);setOffset(0)}}>
       <strong>{item.name??item.path}</strong> <small>{"edge" in row?row.edge.kind+(row.edge.inferred?" · "+t("aura.inferred"):""):item.kind}</small>
       <div>{item.snippet?item.line+" · "+item.snippet:item.path??item.source}</div>
     </button>
   })}
   {offset>0&&<button type="button" className="lce-chip" onClick={()=>setOffset(0)}>{t("aura.first")}</button>}
   {page.next_offset!==null&&<button type="button" className="lce-chip" onClick={()=>setOffset(page.next_offset??0)}>{t("aura.more")} →</button>}
   </>}
 </section>
}
