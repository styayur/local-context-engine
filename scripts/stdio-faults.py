"""Black-box Windows stdio tests. Keep the server isolated from personal settings."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

exe = Path(sys.argv[1]).resolve(strict=True)
report = dict(sha=subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
              binary_sha256=hashlib.sha256(exe.read_bytes()).hexdigest())

def frame(method, id=None, **params):
    obj = dict(jsonrpc="2.0", method=method, params=params)
    if id is not None:
        obj["id"] = id
    return json.dumps(obj).encode() + b"\n"

def run(payload):
    result = subprocess.run([exe], env=dict(os.environ, LOCALAPPDATA=str(base)),
                            input=payload, capture_output=True, timeout=25, check=True)
    return [json.loads(line) for line in result.stdout.splitlines()]

with tempfile.TemporaryDirectory(prefix="amcb") as tmp:
    base = Path(tmp)
    config = base / "LocalContextEngine" / "settings.json"
    config.parent.mkdir()
    config.write_bytes(b'{"contentRoots":[')
    probe = frame("tools/call", 1, name="search_content", arguments={"query": "abc"})
    lines = run(b"{\n" + b"Z"*131072 + b"\n" + probe + frame("ping", 2))
    assert [l["error"]["code"] for l in lines[:2]] == [-32700, -32600], lines
    assert lines[2]["result"]["structuredContent"]["results"] == []
    assert lines[3]["id"] == 2 and "result" in lines[3]
    assert config.read_bytes() == b'{"contentRoots":['
    report["parse_oversize_corrupt_config_recovery"] = True

    root = base / "fixtures"
    root.mkdir()
    for i in range(512):
        (root / f"unit{i}.rs").write_text("fn abc() {}", encoding="utf-8")
    config.write_text(json.dumps({"contentRoots": [str(root)]}), encoding="utf-8")
    # Submit a second request and cancel it while the first traverses real files.
    burst = probe + frame("ping", 2) + frame("notifications/cancelled", requestId=2)
    burst += b"".join(frame("ping", i) for i in range(3, 67))
    lines = run(burst)
    assert sorted(l["id"] for l in lines) == [1, *range(3, 67)]
    assert next(l for l in lines if l["id"] == 1)["result"]["structuredContent"]["results"]
    errors = [l["error"]["code"] for l in lines if "error" in l]
    assert errors and set(errors) == {-32000}
    report.update(requests=66, cancelled=1, queue_full=len(errors), completed=len(lines)-len(errors))

    # A process interruption must not invalidate the grant or strand a text cache.
    with subprocess.Popen([exe], env=dict(os.environ, LOCALAPPDATA=str(base)),
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
        child.stdin.write(frame("ping", 3))
        child.stdin.flush()
        assert json.loads(child.stdout.readline())["id"] == 3
        child.stdin.write(probe)
        child.stdin.flush()
        child.kill()
        child.wait(timeout=5)
    assert run(probe)[0]["result"]["structuredContent"]["results"]
    config.write_text("{}", encoding="utf-8")
    assert not run(probe)[0]["result"]["structuredContent"]["results"]
    report["restart_and_revoke"] = True
print(json.dumps(report, indent=2))
