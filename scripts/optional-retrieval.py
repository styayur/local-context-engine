"""Optional isolated CPU evaluation. No downloads and no access to user documents."""

import hashlib
import importlib.metadata as md
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile
import time

os.environ.update(
    TOKENIZERS_PARALLELISM="false", HF_HUB_OFFLINE="1", LANCEDB_DISABLE_TELEMETRY="true"
)
import psutil

base = Path("crates/benchmarks/retrieval")
model = Path("target/p2-model")
out = Path(sys.argv[1])
if out.exists():
    raise SystemExit("Choose a new evidence path")
tmp = tempfile.TemporaryDirectory()
work = Path(tmp.name)


def disk(folder):
    return sum(f.stat().st_size for f in folder.rglob("*") if f.is_file())


docs = {
    p.relative_to(base / "corpus").as_posix(): p.read_text("utf8")
    for p in sorted((base / "corpus").rglob("*"))
    if p.is_file()
}
names = list(docs)
queries = json.loads((base / "queries.json").read_text("utf8"))["queries"]
assert len(docs) == 9 and len(queries) == 8
process = psutil.Process()
result = dict(
    revision=subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
    started_utc=time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    run="experimental",
    packages={},
    measurements={},
    errors={},
)
for name in (
    "onnxruntime",
    "numpy",
    "tokenizers",
    "qdrant-edge-py",
    "lancedb",
    "pyarrow",
    "tantivy",
    "tree-sitter",
    "tree-sitter-cpp",
):
    package = md.distribution(name)
    result["packages"][name] = {
        "version": package.version,
        "installed_bytes": sum(f.size or 0 for f in package.files or []),
    }


def save():
    out.write_text(json.dumps(result, indent=2, ensure_ascii=False), encoding="utf8")


def ms(t):
    return round((time.perf_counter() - t) * 1000, 4)


def stage(name, fn):
    start = time.perf_counter()
    before = process.memory_info().rss
    try:
        fn()
    except Exception as err:
        import traceback

        traceback.print_exc()
        result["errors"][name] = type(err).__name__
    result["measurements"][name] = {
        "total_ms": ms(start),
        "rss_delta_bytes": process.memory_info().rss - before,
    }
    save()


def evaluate(name, fn):
    rows = []
    for i, q in enumerate(queries):
        timings = []
        for attempt in range(11):
            t = time.perf_counter()
            hits = fn(i, q["text"])
            if attempt:
                timings.append(ms(t))
        expected = set(q["relevant"])
        rows.append(
            dict(
                id=q["id"],
                hits=hits,
                ms=timings,
                hit1=int(bool(expected.intersection(hits[:1]))) if expected else None,
                recall5=len(expected.intersection(hits[:5])) / len(expected)
                if expected
                else None,
            )
        )
    valid = [r for r in rows if r["recall5"] is not None]
    result[name] = dict(
        samples=rows,
        recall5=sum(r["recall5"] for r in valid) / len(valid),
        success1=sum(r["hit1"] for r in valid) / len(valid),
        p95_ms=sorted(x for r in rows for x in r["ms"])[75],
    )
    print(
        name,
        result[name]["recall5"],
        result[name]["success1"],
        result[name]["p95_ms"],
        flush=True,
    )


def fts():
    db = sqlite3.connect(work / "data.sqlite")
    db.execute(
        "CREATE VIRTUAL TABLE data USING fts5(path UNINDEXED, body, tokenize='unicode61')"
    )
    db.executemany("INSERT INTO data VALUES(?,?)", docs.items())
    db.commit()

    def run(_, query):
        terms = " OR ".join('"' + part + '"' for part in re.findall(r"\w+", query))
        return [
            x[0]
            for x in db.execute(
                "SELECT path FROM data WHERE data MATCH ? ORDER BY rank, path LIMIT 5",
                (terms,),
            )
        ]

    evaluate("fts5", run)
    result["sqlite"] = [sqlite3.sqlite_version, (work / "data.sqlite").stat().st_size]
    db.close()


stage("sqlite", fts)


def lexical():
    import tantivy

    schema = tantivy.SchemaBuilder()
    schema.add_text_field("body")
    schema.add_text_field("path", stored=True)
    folder = work / "tantivy"
    folder.mkdir()
    index = tantivy.Index(schema.build(), path=str(folder))
    writer = index.writer(heap_size=20_000_000, num_threads=1)
    for path, text in docs.items():
        writer.add_document(tantivy.Document(body=text, path=path))
    writer.commit()
    index.reload()
    reader = index.searcher()

    def run(_, query):
        q = index.parse_query(
            " OR ".join('"' + term + '"' for term in re.findall(r"\w+", query)),
            ["body"],
        )
        return [
            reader.doc(addr)["path"][0] for _, addr in reader.search(q, limit=5).hits
        ]

    evaluate("tantivy", run)
    result["tantivy_bytes"] = disk(folder)
    writer.wait_merging_threads()


stage("tantivy", lexical)


def parse():
    from tree_sitter import Language, Parser
    import tree_sitter_cpp

    parser = Parser(Language(tree_sitter_cpp.language()))
    src = docs["repo-a/code.cpp"].encode()
    t = time.perf_counter()
    tree = parser.parse(src)
    elapsed = ms(t)
    assert not tree.root_node.has_error
    start = src.index(b"max_of")
    line = src[:start].count(b"\n")
    column = start - (src.rfind(b"\n", 0, start) + 1)
    tree.edit(
        start,
        start + 6,
        start + 6,
        (line, column),
        (line, column + 6),
        (line, column + 6),
    )
    t = time.perf_counter()
    update = parser.parse(src.replace(b"max_of", b"min_of"), tree)
    updated = ms(t)
    assert not update.root_node.has_error

    def symbols(n):
        return (
            [n.text.decode()]
            if n.type == "identifier"
            else [s for c in n.children for s in symbols(c)]
        )

    assert "min_of" in symbols(update.root_node)
    result["cpp"] = {
        "cold_ms": elapsed,
        "incremental_ms": updated,
        "symbol_after": "min_of",
    }


stage("tree_sitter_cpp", parse)


def embed():
    global v, qs
    import numpy as np
    import onnxruntime as ort
    from tokenizers import Tokenizer

    result["model_bytes"] = disk(model)
    for file, digest in [
        (
            "model_quint8_avx2.onnx",
            "98a01d88b7de996cdea58c32ca71208c09968d143798814b2ea09d3439dc334f",
        ),
        (
            "tokenizer.json",
            "2c3387be76557bd40970cec13153b3bbf80407865484b209e655e5e4729076b8",
        ),
    ]:
        if hashlib.sha256((model / file).read_bytes()).hexdigest() != digest:
            raise ValueError("Unexpected model or tokenizer digest")
    tok = Tokenizer.from_file(str(model / "tokenizer.json"))
    tok.enable_truncation(max_length=128)
    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 1
    opts.inter_op_num_threads = 1
    t = time.perf_counter()
    session = ort.InferenceSession(
        str(model / "model_quint8_avx2.onnx"),
        sess_options=opts,
        providers=["CPUExecutionProvider"],
    )
    result["load_ms"] = ms(t)

    def vector(text):
        enc = tok.encode(text)
        args = {
            "input_ids": enc.ids,
            "attention_mask": enc.attention_mask,
            "token_type_ids": enc.type_ids,
        }
        matrix = session.run(
            None,
            {
                i.name: np.array([args[i.name]], dtype=np.int64)
                for i in session.get_inputs()
            },
        )[0][0]
        pooled = matrix[np.array(enc.attention_mask) == 1].mean(axis=0)
        return pooled / np.linalg.norm(pooled)

    v = np.stack([vector(x) for x in docs.values()])
    latency = []
    values = []
    for q in queries:
        t = time.perf_counter()
        values.append(vector(q["text"]))
        latency.append(ms(t))
    result["query_embedding_ms"] = latency
    qs = np.stack(values)
    assert v.shape == (9, 384)
    evaluate("dense", lambda i, _: [names[j] for j in np.argsort(-v.dot(qs[i]))[:5]])


stage("onnx", embed)


def edge():
    import qdrant_edge as q

    folder = work / "edge"
    folder.mkdir()
    shard = q.EdgeShard.create(
        str(folder),
        q.EdgeConfig(
            vectors={"doc": q.EdgeVectorParams(size=384, distance=q.Distance.Cosine)}
        ),
    )
    points = [q.Point(id=int(i), vector={"doc": x.tolist()}) for i, x in enumerate(v)]
    shard.update(q.UpdateOperation.upsert_points(points))

    def run(i, _):
        request = q.SearchRequest(
            query=q.Query.Nearest(qs[i].tolist(), using="doc"), limit=5
        )
        return [names[p.id] for p in shard.search(request)]

    evaluate("qdrant_edge", run)
    target = names.index("repo-a/deleted.md")
    shard.update(q.UpdateOperation.delete_points([target]))
    assert names[target] not in run(5, "")
    shard.flush()
    result["edge_delete"] = True
    result["edge_logical_bytes"] = disk(folder)
    if hasattr(shard, "close"):
        shard.close()


stage("qdrant_edge", edge)


def lance():
    import lancedb

    folder = work / "lance"
    db = lancedb.connect(str(folder))
    table = db.create_table(
        "fixture", [dict(id=i, vector=x.tolist()) for i, x in enumerate(v)]
    )

    def run(i, _):
        return [
            names[r["id"]]
            for r in table.search(qs[i].tolist()).metric("cosine").limit(5).to_list()
        ]

    evaluate("lancedb", run)
    target = names.index("repo-a/deleted.md")
    table.delete(f"id = {target}")
    assert names[target] not in run(5, "")
    result["lance_delete"] = True
    result["lance_logical_bytes"] = disk(folder)


stage("lancedb", lance)

if "dense" in result and "tantivy" in result:

    def fused(i, _):
        score = {}
        for variant in ["dense", "tantivy"]:
            for rank, key in enumerate(result[variant]["samples"][i]["hits"], 1):
                score[key] = score.get(key, 0) + 1 / (60 + rank)
        return sorted(score, key=score.get, reverse=True)[:5]

    evaluate("rrf", fused)
save()
tmp.cleanup()
sys.exit(bool(result["errors"]))
