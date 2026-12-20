"""AMCB v1. Synthetic engineering retrieval and stdio safety checks, Windows only."""
import argparse
import hashlib
import json
import math
import os
import platform
import shutil
import socket
import subprocess
import tempfile
import time
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("server", type=Path)
parser.add_argument("--out", type=Path, default=Path("target/amcb.json"))
parser.add_argument("--soak", type=int, default=0, help="seconds, e.g. 86400")
options = parser.parse_args()
binary = options.server.resolve(strict=True)
options.out.parent.mkdir(parents=True, exist_ok=True)
if options.out.exists():
    raise SystemExit("Choose a new evidence file")
data = {
    "sha": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
    "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
    "os": platform.platform(), "cpu": platform.processor(), "corpus": "AMCB-v1",
    "started_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    "samples": [], "checks": {}, "rg": [], "soak": [],
}
def persist():
    tmp = options.out.with_suffix(".tmp")
    tmp.write_text(json.dumps(data, indent=2), encoding="utf-8")
    tmp.replace(options.out)

def rpc(method, params):
    global serial
    serial += 1
    start = time.perf_counter()
    message = {"jsonrpc":"2.0","id":serial,"method":method,"params":params}
    proc.stdin.write(json.dumps(message)+"\n")
    proc.stdin.flush()
    line = proc.stdout.readline()
    elapsed = round((time.perf_counter()-start)*1000, 3)
    result = json.loads(line)
    assert result["id"] == serial and "error" not in result, result.get("error")
    return result["result"], elapsed

def tool(name, **kwargs):
    result, ms = rpc("tools/call", {"name":name,"arguments":kwargs})
    if result.get("isError"):
        raise RuntimeError(result["content"][0]["text"])
    assert json.loads(result["content"][0]["text"]) == result["structuredContent"]
    return result["structuredContent"], ms

def p95(samples):
    return sorted(samples)[math.ceil(len(samples)*.95)-1]

def exercise(root):
    checks=data["checks"]
    meta={"io.modelcontextprotocol/protocolVersion":"2026-07-28",
          "io.modelcontextprotocol/clientInfo":{"name":"AMCB","version":"1"},
          "io.modelcontextprotocol/clientCapabilities":{}}
    checks["discover"]=rpc("server/discover",{"_meta":meta})[0]["resultType"]=="complete"
    for v in ["2024-11-05","2025-03-26","2025-06-18","2025-11-25"]:
        checks[v]=rpc("initialize",{"protocolVersion":v})[0]["protocolVersion"]==v
    tools={x["name"] for x in rpc("tools/list",{})[0]["tools"]}
    checks["readonly"]=not tools.intersection({"record_selection","terminate_process","shell"})
    checks["nine"]={"search","search_content","get_entity","get_related_entities",
        "get_project_context","get_changes_since","get_capabilities","index_status","explain_query"} <= tools
    checks["scope"]=rpc("tools/call",{"name":"search_content",
        "arguments":{"query":"forbidden","root":str(root.parent)}})[0]["isError"]
    checks["no_leak"]=not tool("search_content",query="forbidden")[0]["results"]
    checks["legacy"]=tool("search_processes",query=binary.stem,limit=2)[0]["results"]!=[]
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        sock.listen()
        rows=tool("search",kind="port",query=str(sock.getsockname()[1]))[0]["results"]
        checks["tcp_owner"]=any(r["attributes"]["pid"]==os.getpid() for r in rows)
    # 20 independent projects. Five task families per project, one expected target each.
    for i in range(20):
        name=f"project{i:02d}"
        token=f"diagnostic{i:02d}"
        key="workspace:"+str(root/name)
        for case,method,args in [
            ("project","search",dict(kind="workspace",query=name)),
            ("repo","search",dict(kind="git",query=name)),
            ("source","search_content",dict(extension="rs",query=token)),
            ("build_log","get_project_context",dict(id=key,kind="log")),
            ("manifest","get_related_entities",dict(id=key,kind="config"))]:
            reply,ms=tool(method,limit=10,**args)
            rows=[r.get("entity",r) for r in reply["results"]]
            valid=any(name in Path(r["path"]).parts and
                (case!="source" or (r["line"]==2 and token in r["snippet"])) for r in rows)
            data["samples"].append(dict(case=case,project=i,hit=valid,ms=ms,
                bytes=len(json.dumps(reply,ensure_ascii=False).encode()),calls=1))
        if shutil.which("rg"):
            start=time.perf_counter()
            found=subprocess.run(["rg","--no-config","--no-ignore-global","-n","-F","-g","*.rs",token,str(root)],
                capture_output=True,check=False)
            data["rg"].append({"project":i,"ms":round((time.perf_counter()-start)*1000,3),
                "hit":found.returncode==0 and name.encode() in found.stdout and b":2:" in found.stdout})
        persist()
    start=tool("search",kind="workspace",limit=1)[0]["observed_ms"]
    updates=[]
    for i in range(20):
        t=time.perf_counter()
        (root/f"project{i:02d}"/"added.txt").write_text(f"changed{i:02d}",encoding="utf-8")
        reply,_=tool("search_content",query=f"changed{i:02d}")
        updates.append(dict(ms=round((time.perf_counter()-t)*1000,3),hit=bool(reply["results"])))
    data["updates"]=updates
    rows=tool("get_changes_since",since=start,limit=100,budget_tokens=65536)[0]["results"]
    checks["changes"]=any(r.get("entity",{}).get("name")=="added.txt" for r in rows)
    data["recall10"]=sum(x["hit"] for x in data["samples"])/100
    data["warm_p95_ms"]=p95([x["ms"] for x in data["samples"]])
    data["incremental_p95_ms"]=p95([x["ms"] for x in updates])
    print(data["checks"],data["recall10"],data["warm_p95_ms"],data["incremental_p95_ms"],flush=True)
    t=time.monotonic()
    while time.monotonic()-t < options.soak:
        result,ms=tool("search_content",query="diagnostic01")
        data["soak"].append([int(time.monotonic()-t),ms,bool(result["results"])])
        persist()
        time.sleep(60)
    data["soak_seconds"]=int(time.monotonic()-t)
    data["max_sample_gap_s"]=max([b[0]-a[0] for a,b in zip(data["soak"],data["soak"][1:])],default=0)

serial=0
with tempfile.TemporaryDirectory(prefix="amcb") as tmp:
    base=Path(tmp)
    root=base/"corpus"
    for i in range(20):
        project=root/f"project{i:02d}"
        (project/".git").mkdir(parents=True)
        for name,body in [("Cargo.toml",f'[package]\nname="unit{i:02d}"'),("lib.rs",f"// sample\nfn diagnostic{i:02d}() {{}}"),
            ("build.log",f"error diagnostic{i:02d}"),("app.exe","synthetic artifact marker"),("credentials.txt","forbidden"),
            (".env","forbidden"),("omitted.txt","forbidden"),(".gitignore","omitted.txt\n")]:
            (project/name).write_text(body,encoding="utf-8")
    (base/"outside.txt").write_text("forbidden",encoding="utf-8")
    os.link(base/"outside.txt",root/"hardlink.txt")
    cfg=base/"LocalContextEngine"
    cfg.mkdir()
    (cfg/"settings.json").write_text(json.dumps({"contentRoots":[str(root)],"indexedDrives":[]}),encoding="utf-8")
    with subprocess.Popen([binary],env={**os.environ,"LOCALAPPDATA":str(base)},stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE,encoding="utf-8") as proc:
        try:
            exercise(root)
        finally:
            proc.stdin.close()
            persist()
            proc.wait(timeout=15)
if not (all(data["checks"].values()) and data["recall10"]>=.90 and data["warm_p95_ms"]<=100 and
        data["incremental_p95_ms"]<=1000 and all(x["hit"] for x in data["updates"]) and data["max_sample_gap_s"]<=90 and all(x[2] for x in data["soak"])):
    raise SystemExit(1)
