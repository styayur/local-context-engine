"""Offline AMCB v2 definition retrieval. Use only the two frozen public Git trees."""
import argparse
from collections import defaultdict
import hashlib
import importlib
import importlib.metadata
import io
import json
import math
from pathlib import Path
import platform
import re
import sqlite3
import subprocess
import tarfile
import time

import psutil
import tantivy
from tree_sitter import Language, Parser

AURA = "50544e8f22e0207933bd6de47ea523dc366a7319"
RG = "4649aa9700619f94cf9c66876e9549d83420e16c"
LANG = {".rs": "rust", ".ts": "typescript", ".tsx": "tsx", ".py": "python",
        ".js": "javascript", ".mjs": "javascript", ".c": "c", ".cpp": "cpp"}
# The oracle deliberately has a narrow scope, independent of parser output.
DECL = re.compile(r"^(?:pub (?:struct|enum|trait|fn)|export (?:interface|function|class|type)|def|class) ([A-Za-z_]\w*)\b")
KINDS = {"struct_item", "enum_item", "trait_item", "function_item", "function_definition",
         "class_definition", "function_declaration", "interface_declaration", "class_declaration",
         "type_alias_declaration", "struct_specifier", "class_specifier"}


def files(repo, sha, roots):
    archive = subprocess.check_output(["git", "-C", repo, "archive", sha, "--", *roots])
    with tarfile.open(fileobj=io.BytesIO(archive)) as stream:
        for item in stream:
            if item.isfile() and Path(item.name).suffix in LANG:
                yield item.name, stream.extractfile(item).read()


def parser(lang):
    module = "typescript" if lang == "tsx" else lang
    api = "language_" + lang if module == "typescript" else "language"
    return Parser(Language(getattr(importlib.import_module("tree_sitter_" + module), api)()))


def symbols(tree):
    stack = [tree.root_node]
    while stack:
        node = stack.pop()
        if node.type in KINDS:
            name = node.child_by_field_name("name")
            if name is None and node.type == "function_definition":
                name = node.child_by_field_name("declarator")
                while name and name.type not in ("identifier", "field_identifier"):
                    name = name.child_by_field_name("declarator")
            if name and not node.has_error:
                yield name.text.decode(), name.start_point.row + 1, name.start_point.column + 1
        stack.extend(reversed(node.named_children))


def elapsed(start):
    return round((time.perf_counter_ns() - start) / 1e6, 5)


def experiment(rg):
    proc = psutil.Process()
    started = time.perf_counter_ns()
    data = {"sources": {"aura": AURA, "ripgrep": RG}, "os": platform.platform(),
            "sqlite": sqlite3.sqlite_version, "python": platform.python_version(),
            "packages": {d.name: d.version for d in importlib.metadata.distributions()},
            "parse_errors": [], "edits": {}, "samples": [], "summary": {}}
    docs = {}
    for label, repo, sha, roots in [
        ("aura", ".", AURA, ["crates", "apps/desktop/src", "scripts"]),
        ("ripgrep", rg, RG, ["crates"])]:
        for name, raw in files(repo, sha, roots):
            docs[label + "/" + name] = raw
    data.update(files=len(docs), source_bytes=sum(map(len, docs.values())),
                archive_ms=elapsed(started), corpus_sha256=hashlib.sha256(
                    b"".join(p.encode() + b"\0" + hashlib.sha256(b).digest()
                             for p, b in sorted(docs.items()))).hexdigest())
    parsers = {lang: parser(lang) for lang in set(LANG.values())}
    for lang, p in sorted(parsers.items()):
        code = {"rust": "fn marker() {}", "python": "def marker(): pass",
                "c": "void marker(void) {}", "cpp": "void marker() {}"}.get(
                    lang, "function marker() {}").encode()
        tree = p.parse(code)
        pos = code.index(b"marker")
        new = code.replace(b"marker", b"edited")
        tree.edit(pos, pos+6, pos+6, (0, pos), (0, pos+6), (0, pos+6))
        start = time.perf_counter_ns()
        after = p.parse(new, tree)
        data["edits"][lang] = {"ms": elapsed(start), "symbols": list(symbols(after))}
        if data["edits"][lang]["symbols"] != [("edited", 1, pos+1)]:
            raise ValueError(lang)
    oracle, lexical, structure = (defaultdict(list) for _ in range(3))
    before = time.perf_counter_ns()
    for path, body in sorted(docs.items()):
        for line, text in enumerate(body.decode().splitlines(), 1):
            match = DECL.match(text)
            if match:
                oracle[match[1]].append((path, line))
            for word in set(re.findall(r"\w+", text)):
                lexical[word].append((path, line))
    data["lexical_and_oracle_ms"] = elapsed(before)
    before = time.perf_counter_ns()
    for path, body in sorted(docs.items()):
        tree = parsers[LANG[Path(path).suffix]].parse(body)
        if tree.root_node.has_error:
            data["parse_errors"].append(path)
        for name, line, _ in symbols(tree):
            structure[name].append((path, line))
    data["structure_ms"] = elapsed(before)
    db = sqlite3.connect(":memory:")
    before = time.perf_counter_ns()
    db.execute("CREATE VIRTUAL TABLE source USING fts5(path UNINDEXED,body)")
    db.executemany("INSERT INTO source VALUES(?,?)", [(k,v.decode()) for k,v in sorted(docs.items())])
    db.commit()
    data["fts5_ms"] = elapsed(before)
    data["fts5_bytes"] = len(db.serialize())
    before = time.perf_counter_ns()
    schema = tantivy.SchemaBuilder()
    schema.add_text_field("body")
    schema.add_text_field("path", stored=True)
    index = tantivy.Index(schema.build())
    writer = index.writer(heap_size=32_000_000, num_threads=1)
    for path, body in sorted(docs.items()):
        writer.add_document(tantivy.Document(path=path, body=body.decode()))
    writer.commit()
    index.reload()
    reader = index.searcher()
    data["tantivy_ms"] = elapsed(before)

    def fts(q):
        return [r[0] for r in db.execute(
            "SELECT path FROM source WHERE source MATCH ? ORDER BY rank,path LIMIT 10",
            ('"' + q + '"',))]

    def tantivy_hits(q):
        query = index.parse_query('"' + q + '"', ["body"])
        return [reader.doc(addr)["path"][0] for _, addr in reader.search(query, limit=10).hits]

    for q in sorted(set(oracle) | {"NoSuchAuraSymbol64001", "不存在的标识符64002"}):
        expected = oracle.get(q, [])
        sample = {"query": q, "expected": expected}
        for method, lookup in [("lexical", lexical.get), ("structure", structure.get),
                               ("fts5", fts), ("tantivy", tantivy_hits)]:
            start = time.perf_counter_ns()
            hits = (lookup(q) or [])[:10]
            ms = elapsed(start)
            truth = expected if method in ("structure", "lexical") else [p for p, _ in expected]
            sample[method] = {"ms": ms, "top": hits, "rank": next(
                (i for i, hit in enumerate(hits, 1) if hit in truth), None)}
        data["samples"].append(sample)
    for method in ("lexical", "structure", "fts5", "tantivy"):
        rows = [s[method] for s in data["samples"] if s["expected"]]
        times = sorted(x["ms"] for x in rows)
        data["summary"][method] = dict(queries=len(rows), top1=sum(x["rank"] == 1 for x in rows),
            top10=sum(x["rank"] is not None for x in rows),
            abstained=sum(not s[method]["top"] for s in data["samples"] if not s["expected"]),
            latency_ms={p: times[math.ceil(p*len(rows)/100)-1] for p in [50, 95, 99]})
    data.update(peak_working_set=proc.memory_info().peak_wset,
                cpu_seconds=sum(proc.cpu_times()[:2]), elapsed_ms=elapsed(started))
    return data


if __name__ == "__main__":
    cli = argparse.ArgumentParser()
    cli.add_argument("ripgrep", type=Path)
    cli.add_argument("output", type=Path)
    args = cli.parse_args()
    result = experiment(args.ripgrep)
    with args.output.open("x", encoding="utf-8") as out:
        json.dump(result, out, ensure_ascii=False, indent=2)
    print(json.dumps({k:v for k,v in result.items() if k != "samples"}, indent=2))
