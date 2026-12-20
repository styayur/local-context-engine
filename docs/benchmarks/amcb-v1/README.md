# AMCB v1 · Windows · 20 December 2026

[Fixed retrieval policy comparison and native process check](POLICY.md)

## Scope and provenance

The production binary in [latest.json](latest.json) was compiled from `38e72d9f036802df082fc847aed6609cc9f53eec` (binary SHA256 in that file). Windows 11 Home Chinese build 26300, AMD Ryzen 7 H 255 with Radeon 780M, 23,872,232 KiB visible RAM, KY3000-512GB SSD. Windows GNU stable Rust 1.100.1, release profile, Node 22.24.0, Python 3.15.2 and ripgrep 16.0.0. This local test is distinct from Windows MSVC installer qualification. Other workloads may be active. Each P95 below uses nearest rank and retains misses.

## Measurements

| Workload | Correct | P95 ms | Total ms |
|---|---:|---:|---:|
| AnamaAura warm MCP, all five families | 100/100 | 15.005 | 900.995 |
| MCP project | 20/20 | 10.998 | 157.764 |
| MCP repo | 20/20 | 9.877 | 156.192 |
| MCP source | 20/20 | 18.061 | 272.887 |
| MCP build_log | 20/20 | 12.052 | 159.103 |
| MCP manifest | 20/20 | 10.011 | 155.049 |
| Write through incremental observation | 20/20 | 45.975 | 745.168 |
| ripgrep source lines, subprocess | 20/20 | 48.749 | 823.809 |
| AnamaAura SDK filename search | 20/20 | 2.318 | 34.366 |
| Filesystem MCP 1.0.0 SDK filename search | 20/20 | 12.236 | 170.992 |

[Planner](masked.csv) reached 8/8 full ordered matches, with a maximum per-query P95 of 10.3194 ms. Accelerator construction took 13,452.7948 ms and estimated 75,796,186 bytes, excluding the store. A new transient 32-bit ASCII pair mask costs four additional bytes per record before allocator overhead. Multi-token or non-ASCII queries bypass the mask. It cannot approve a hit and is rebuilt after cache loads.

The main 100-task run used 100 retrieval calls, 162404 bytes of reserialized structured results, and single-target Recall@10 of 1.000. [Prior binary](verified.json) from bfb3794 measured 7.506 ms warm and 16.043 ms incremental. The corresponding [fault](verified-faults.json), [SDK](verified-sdk.json) and [alias](verified-alias.json) results are preserved.

Each project contains a synthetic Git marker, Cargo manifest, source, log, artifact marker, sensitive exclusions and an ignored file. [amcb.py](../../../scripts/amcb.py) generates 20 projects and executes five tasks per project over real Windows stdio. Each has one expected target. Project discovery, repository discovery, typed source line, related log and manifest are scored independently. Recall@10 is the fraction of these single-target tasks with a correct hit. The measured interval is one warm tool round trip. The setup knows project IDs, so it excludes their discovery cost. Incremental samples include file creation through observation in a fresh query. This small working set is useful for regression. It cannot establish general agent accuracy, stability on large source trees or Git status.

The planner [probe](../../../crates/benchmarks/examples/planner_probe.rs) generates a million records at seed `0x1234_5678_9ABC_DEF0`, checks the entire ordered ID sequence against linear search and times the first 2,000 matches after three warmups, 40 samples per query. It excludes I/O, native providers and ranking. Index estimates exclude other resident memory. [Original concurrent run](million.csv) exceeded 30 ms twice (61.6970 and 36.4427). [Second run](idle.csv) still overlapped compilation and hit 31.5993 despite its filename. These interim probes predate a recorded build revision. [Lower contention rerun](final.csv) on `7652d97808c0b133aa488df3186ce17ddc3f0382` peaked at 25.6214 ms. [Intermediate run](optimized.csv) on `bfb3794b77399ad0e6d2a936c83534ed4f0766de` avoided allocating a lowercase extension per candidate and repeating a failed single-token match. It still reached 47.5144 ms under load, motivating the in-memory prefilter. The gate remains 30 ms per query. This series does not establish a guarantee under load.

### Earlier captures

[First](test1.json) and [second](probe.json) 100-task trials exceeded 100 ms at 203.604 and 706.045 ms. [Bounded work](opt.json) reached 33.028 ms. [Selective snapshots](selective.json) reached 8.168 ms by avoiding unrelated live process enumeration for project-only calls. Those development captures record the checkout at invocation and executable digest. Some were compiled during edits, so the checkout alone cannot reconstruct those executables. [Clean c761774 rerun](candidate.json) measured 12.526 ms. Previous SDK runs [one](sdk-1.json), [two](sdk-2.json) and [alias](sdk-legacy.json) are included. Latencies fluctuate with load. [Fault injection](latest-faults.json) exercises corrupted settings, oversized and malformed frames, queue backpressure, cancellation, process interruption and grant revocation.

### Comparisons and gaps

The [TypeScript SDK comparison](../../../scripts/sdk-compare.mjs) uses the same 20 unique filenames in a separate temporary corpus with one client per server. Each result must include the expected absolute path. [Compatibility alias](latest-alias.json) repeats the comparison. Filesystem MCP returns paths and AnamaAura includes structured evidence. The ripgrep trial seeks the same 20 source lines using a new CLI process per search. Cold startup, protocol overhead and output differences prevent combining these into a ranking. A [separate cold-process trial](NATIVE.md) tests Everything portable file-list export and osqueryi alongside the same AnamaAura executable. No live model A/B, actual model token counts, network trace or completed continuous 24-hour result is claimed. Bytes and tool calls are measured separately. The zero-hit denial checks cover only their fixtures.

## Reproduce from repository root on Windows

Use a writable local NTFS temp directory, an empty evidence destination, ripgrep on PATH and the selected commit. SDK setup is separate from the shipped dependencies.

```powershell
cargo build --release --locked -p search-mcp
cargo run --release --locked -p lce-benchmarks --example planner_probe -- 1000000
python scripts/amcb.py target/release/anamaaura-mcp.exe --out target/amcb.json
python scripts/stdio-faults.py target/release/anamaaura-mcp.exe
npm install --prefix target/clients --ignore-scripts --no-save @modelcontextprotocol/sdk@1.32.3 @modelcontextprotocol/server-filesystem@1.0.0
node scripts/sdk-compare.mjs target/release/anamaaura-mcp.exe target/sdk.json
node scripts/sdk-compare.mjs target/release/localsearch-mcp.exe target/alias.json
cargo run --release --locked -p lce-benchmarks --bin retrieval_experiments
python scripts/amcb.py target/release/anamaaura-mcp.exe --out target/soak.json --soak 86400
```

## Experimental retrieval

[Four variants](experimental.txt) use the [frozen corpus and qrels](../../../crates/benchmarks/retrieval/). Only the first two lines containing machine-specific paths were removed. This is a nine-document, eight-query research run. BM25 and BM25 plus hashed character-bigram cosine both achieve 1.000 success@1 and 1.000 Recall@5 on non-empty qrels. Deduplication, freshness checks and a three-document, 2,000-byte budget yield 0.917 Recall@5. The hybrid returned irrelevant material on q7. All four miss q8's synonym. Character overlap is a lexical heuristic. There is no production embedding or semantic tool.

## Component decisions

[Optional CPU experiment](OPTIONAL.md) follows the initial review with measured Python bindings, a pinned multilingual encoder and raw samples.

| Candidate | Fit and evaluation boundary |
|---|---|
| [Tantivy](https://github.com/quickwit-oss/tantivy) | Rust inverted index. A possible durable alternative if larger corpora justify segment management, deletion handling and private disk storage. |
| [SQLite FTS5](https://www.sqlite.org/fts5.html) | Transactional metadata plus postings would simplify crash recovery. Persistent text and journal retention need explicit deletion and privacy tests. |
| [ripgrep](https://github.com/BurntSushi/ripgrep) | Used for the line comparison. Reuse its ignore matcher with explicit local traversal and opened-handle verification in production. |
| [Qdrant Edge](https://qdrant.tech/edge/) | Embedded vector search would require real relevance gains, update and deletion tests and a separate index lifecycle. |
| [LanceDB](https://github.com/lancedb/lancedb) | Rust and Arrow integration suits a larger columnar corpus. Measure storage overhead and update cost first. |
| [ONNX Runtime](https://onnxruntime.ai/docs/) | A CPU execution option. Model redistribution rights, native binaries, versioning and cold-start cost need independent checks. |
| [Tree-sitter](https://tree-sitter.github.io/tree-sitter/) | Incremental parsing could improve symbol evidence. Grammar selection, per-grammar licensing and malformed-input costs remain open. |

This is a design review plus a measured lexical experiment. No installed size, peak memory, disk cost, latency, bilingual quality or license clearance is attributed to unevaluated binaries. Keep optional dependencies outside the default build pending a versioned, measured comparison.
