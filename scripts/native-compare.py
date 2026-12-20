"""Windows-only, explicit fixture, no installation. Pass paths to verified local binaries."""

import csv
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time

aura, everything, osquery = [Path(p).resolve(strict=True) for p in sys.argv[1:4]]
out = Path(sys.argv[4])
if out.exists():
    raise SystemExit("Choose a new output path")
results = {
    "checkout": subprocess.check_output(
        ["git", "rev-parse", "HEAD"], text=True
    ).strip(),
    "started_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    "sha256": {
        p.name: hashlib.sha256(p.read_bytes()).hexdigest()
        for p in (aura, everything, osquery)
    },
    "samples": [],
}


def execute(exe, args, payload=None):
    process = subprocess.run(
        [exe, *args],
        cwd=home,
        env=environment,
        input=payload or b"",
        capture_output=True,
        timeout=30,
        creationflags=subprocess.CREATE_NO_WINDOW,
    )
    if process.returncode:
        raise RuntimeError(f"{exe.name} exited with {process.returncode}")
    return process.stdout.decode("utf-8-sig")


def sql(query):
    return json.loads(execute(osquery, ["--json", query]))


def mcp(kind, query):
    request = {
        "jsonrpc": "2.0",
        "method": "tools/call",
        "id": 1,
        "params": {
            "name": "search",
            "arguments": {"kind": kind, "query": query, "limit": 10},
        },
    }
    response = execute(aura, [], (json.dumps(request) + "\n").encode())
    return json.loads(response)["result"]["structuredContent"]["results"]


def measure(i, case, tool, operation):
    started = time.perf_counter()
    try:
        hit = operation()
        error = None
    except Exception as exc:
        hit = False
        error = type(exc).__name__
    results["samples"].append(
        dict(
            index=i,
            case=case,
            tool=tool,
            hit=hit,
            error=error,
            ms=round(1000 * (time.perf_counter() - started), 4),
        )
    )
    out.write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")


with tempfile.TemporaryDirectory(prefix="amcb") as tmp:
    home = Path(tmp)
    corpus = home / "files"
    corpus.mkdir()
    names = [f"demo{i:02d}.rs" for i in range(20)]
    for name in names:
        (corpus / name).write_text("// " + name)
    profile = home / "LocalContextEngine"
    profile.mkdir()
    (profile / "settings.json").write_text(
        json.dumps({"indexedDrives": [], "contentRoots": [str(corpus)]})
    )
    environment = {**os.environ, "LOCALAPPDATA": str(home), "APPDATA": str(home)}
    directory = str(corpus).replace("'", "''")
    for i, name in enumerate(names):
        expected = corpus / name

        def efu():
            path = home / f"result{i}.efu"
            execute(
                everything,
                [
                    "-create-file-list",
                    str(path),
                    str(corpus),
                    "-create-file-list-include-only-files",
                    name,
                ],
            )
            with path.open(encoding="utf-8-sig", newline="") as f:
                files = [
                    Path(r[0])
                    for r in list(csv.reader(f))[1:]
                    if r and r[0].endswith(".rs")
                ]
            return files == [expected]

        def via_sql():
            found = sql(
                f"SELECT path FROM file WHERE directory='{directory}' AND filename='{name}';"
            )
            return [Path(r["path"]) for r in found] == [expected]

        def via_mcp():
            return [Path(r["path"]) for r in mcp("file", name)] == [expected]

        runs = [
            ("Everything EFU", efu),
            ("osqueryi", via_sql),
            ("AnamaAura MCP", via_mcp),
        ]
        for tool, operation in runs[i % 3 :] + runs[: i % 3]:
            measure(i, "filename", tool, operation)
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            listener.listen()
            port = listener.getsockname()[1]

            def owner_sql():
                rows = sql(
                    f"SELECT pid FROM listening_ports WHERE port={port} AND protocol=6 AND address='127.0.0.1';"
                )
                return any(int(r["pid"]) == os.getpid() for r in rows)

            def owner_mcp():
                return any(
                    r["attributes"]["pid"] == os.getpid()
                    and r["attributes"]["port"] == port
                    for r in mcp("port", str(port))
                )

            for tool, operation in [
                ("osqueryi", owner_sql),
                ("AnamaAura MCP", owner_mcp),
            ][:: 1 if i % 2 == 0 else -1]:
                measure(i, "tcp_owner", tool, operation)
for case, tool in sorted({(r["case"], r["tool"]) for r in results["samples"]}):
    rows = [r for r in results["samples"] if (r["case"], r["tool"]) == (case, tool)]
    print(
        case,
        tool,
        sum(r["hit"] for r in rows),
        sorted(r["ms"] for r in rows)[18],
        set(r["error"] for r in rows),
    )
assert len(results["samples"]) == 100 and all(r["hit"] for r in results["samples"])
