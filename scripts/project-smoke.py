"""Real disposable Rust project, Git metadata and TCP linkage test. No elevated privileges."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

binary = Path(sys.argv[1]).resolve(strict=True)
serial = 0

def tool(name, **kwargs):
    global serial
    serial += 1
    frame = {"jsonrpc":"2.0","id":serial,"method":"tools/call",
             "params":{"name":name,"arguments":kwargs}}
    server.stdin.write(json.dumps(frame)+"\n")
    server.stdin.flush()
    result = json.loads(server.stdout.readline())["result"]
    assert not result.get("isError"), name
    return result["structuredContent"]

source = """
use std::net::TcpListener;
fn main() {
    let socket = TcpListener::bind(("127.0.0.1",0)).unwrap();
    println!("{}", socket.local_addr().unwrap().port());
    let mut control = String::new();
    std::io::stdin().read_line(&mut control).unwrap();
}
"""
report = {"revision":subprocess.check_output(["git","rev-parse","HEAD"],text=True).strip(),
          "binary_sha256":hashlib.sha256(binary.read_bytes()).hexdigest()}
with tempfile.TemporaryDirectory(prefix="aura") as tmp:
    base = Path(tmp)
    root = base/"project"
    root.mkdir()
    cfg = base/"LocalContextEngine"
    cfg.mkdir()
    (cfg/"settings.json").write_text(json.dumps({"contentRoots":[str(root)],"indexedDrives":[]}),encoding="utf-8")
    subprocess.run(["git","init","--quiet",str(root)],check=True)
    (root/"Cargo.toml").write_text('[package]\nname="aura_listener"\nversion="0.1.0"\nedition="2021"\n')
    (root/"src").mkdir()
    (root/"src"/"main.rs").write_text(source)
    (root/"build.log").write_text("error E0317: synthetic diagnostic fixture")
    child = root/"aura_listener.exe"
    subprocess.run(["rustc","--edition=2021","src/main.rs","-o",str(child)],cwd=root,check=True)
    with subprocess.Popen([child],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True) as listener, \
         subprocess.Popen([binary],stdin=subprocess.PIPE,stdout=subprocess.PIPE,encoding="utf-8",
                          env=dict(os.environ,LOCALAPPDATA=str(base))) as server:
        try:
            port = int(listener.stdout.readline())
            workspace = tool("search",kind="workspace",query="project")["results"][0]
            assert Path(workspace["path"]) == root
            key = workspace["id"]
            project = tool("get_project_context",id=key,limit=30)["results"]
            kinds = {n["entity"]["kind"] for n in project}
            report["relations"] = sorted(kinds)
            assert {"git","log","config","artifact","toolchain","language"} <= kinds, sorted(kinds)
            proc = next(n for n in project if n["entity"]["attributes"].get("pid")==listener.pid)
            assert proc["edge"]["inferred"] and proc["edge"]["kind"]=="image_under_root"
            entity = tool("get_entity",id=proc["entity"]["id"])["entity"]
            assert entity["attributes"]["workspace"] == key
            ports = tool("get_related_entities",id=entity["id"],kind="port")["results"]
            assert any(r["entity"]["attributes"]["port"]==port and not r["edge"]["inferred"] for r in ports)
            report["inferred_workspace_and_observed_port"] = True
            listener.stdin.close()
            listener.wait(timeout=10)
            rows = tool("search",kind="port",query=str(port))["results"]
            report["closed_listener_gone"] = all(r["attributes"]["pid"]!=listener.pid for r in rows)
            assert report["closed_listener_gone"]
        finally:
            listener.stdin.close()
            server.stdin.close()
            listener.wait(timeout=10)
            server.wait(timeout=10)
print(json.dumps(report,indent=2))
