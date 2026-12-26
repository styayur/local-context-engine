# AMCB v2 · Definition retrieval

This offline experiment measures source locations in the public [AnamaAura](https://github.com/styayur/AnamaAura/tree/50544e8f22e0207933bd6de47ea523dc366a7319) (MPL-2.0) and [ripgrep](https://github.com/BurntSushi/ripgrep/tree/4649aa9700619f94cf9c66876e9549d83420e16c) (MIT option) Git trees. The [raw capture](definitions.json) records all hits, misses, file paths, line numbers, package versions, corpus digest and timings. No source from the second repository or grammar binaries is redistributed.

The [driver](../../../scripts/amcb-v2.py) takes all supported files in the listed subtrees, including duplicate names. A separate anchored expression labels public Rust items, exported JS/TS declarations and Python functions and classes starting in column one. Every distinct labeled name becomes a query. Multiple locations are acceptable. Two more queries have no answer. This narrow oracle excludes most methods and multiline signatures. It can match declarations in examples and strings. These are known-name lookup tasks with no training or generalization claim.

| Method | Required match | First of 448 | Within ten | Empty on negatives |
|---|---|---:|---:|---:|
| Exact word postings | File and line | 110 | 361 | 2/2 |
| Tree-sitter name postings | File and line | 419 | 448 | 2/2 |
| SQLite FTS5 | File | 259 | 438 | 2/2 |
| Tantivy | File | 260 | 439 | 2/2 |

Both location methods use path then source order. The lexical baseline includes references and comments. The structural index adds declaration evidence. Neither is a measurement of the shipped MCP tool. The file-level experiments use default tokenization and ranking. Comparing their scores directly with the location methods would change the task. Percentiles in the capture cover lookup only after index construction, with one sample per positive query. Python dictionary lookups exclude parsing and RPC.

On Windows build 26300, 191 files (2,540,944 bytes) took 949 ms to parse and collect symbols. The combined process peaked at 87,691,264 bytes of resident memory. Each grammar also underwent a same-length single-line incremental rename with a checked line and byte column. This does not cover all edits, malformed input or large trees. C and C++ have edit fixtures only. The installed Tree-sitter binding and six grammar distributions each include an MIT license. Tantivy reports MIT and psutil BSD-3-Clause. Keep these research dependencies outside the application.

## Reproduce on Windows

From a checkout with the pinned AnamaAura Git object, first obtain the public corpus and isolated wheels. The experiment itself reads only local Git objects and never executes corpus code.

~~~powershell
git clone --depth 1 --branch 14.1.1 https://github.com/BurntSushi/ripgrep.git target/rg
uv venv --python 3.12 target/bench
uv pip install --only-binary :all: --python target/bench/Scripts/python.exe -r docs/benchmarks/amcb-v2/requirements.txt
target/bench/Scripts/python.exe -X utf8 scripts/amcb-v2.py target/rg target/definitions.json
~~~

Keep [AMCB v1](../amcb-v1/README.md) and its negative evidence. These data alone cannot qualify a release or justify shipping a parser.
