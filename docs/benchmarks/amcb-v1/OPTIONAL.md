# Experimental multilingual retrieval on Windows

The [raw measurements](optional.json) use the [same nine documents and eight queries](../../../crates/benchmarks/retrieval) as the lexical experiment. The source tree at capture was 729e24adf7957c8c4f055f78256bec9c060a6121, on the [AMCB host](README.md), with CPython 3.12.16 and concurrent builds. The [driver](../../../scripts/optional-retrieval.py) was outside that checkout during measurement. The checked-in version adds explicit model integrity errors and temporary-directory cleanup. This program is limited to the test corpus. It does not add any model, database, parser or network client to the Windows application.

| Method | Success@1 | Recall@5 | Warm P95 ms | Local data bytes |
|---|---:|---:|---:|---:|
| SQLite 3.54.1 FTS5 unicode61 | 0.833 | 0.833 | 0.1057 | 24,576 |
| Tantivy 0.27.0 default tokenizer | 0.833 | 0.833 | 0.0283 | 4,075 |
| Normalized dense dot product | 1.000 | 1.000 | 0.0288 | 13,824 raw document vectors |
| Qdrant Edge 0.9.0 cosine | 1.000 | 1.000 | 12.8198 | 136,348,271 |
| LanceDB 0.42.1 cosine | 1.000 | 1.000 | 79.3807 | 16,346 |
| Reciprocal rank fusion of dense and Tantivy | 1.000 | 1.000 | 0.0072 | Uses the two input lists |

- Quality averages cover all six queries with non-empty reference sets. All eight queries including both empty sets are recorded. Both lexical variants missed the C++ template query. The model finds it. Both stores returned the deleted-file fixture before invalidation and removed it after explicit deletion. The raw dense and hybrid top lists still return material for the empty synonym query. No abstention threshold was tuned. This set is too small to claim semantic superiority.
- One warmup and ten timed samples for each of eight queries give 80 samples per backend. The nearest-rank P95 is sample 76. Dense timing excludes embedding. Fusion timing covers merging already returned top-five lists at reciprocal rank constant 60. These are distinct processing stages. Logical disk sizes include reserved files for stored indexes and exclude the shared model. Sparse allocation, compaction and the nine-document corpus can distort size comparisons.
- CPU-only ONNX Runtime 1.32.0 loaded the quantized encoder in 4,274.8731 ms. Eight single-query encodes took 12.1035–30.7431 ms. We used mean pooling over non-padding tokens and unit-normalized 384-dimensional vectors, capped at 128 input tokens, one inference thread. Model plus tokenizer add 127,535,388 bytes. The Python distributions alone occupy about 50.5 MB for ONNX Runtime, 31.6 MB for Qdrant, 290.2 MB for LanceDB and 89.6 MB for Arrow. The raw file includes per-stage process RSS changes, which can include module imports, file cache effects and releases of unrelated allocations. They are neither peak values nor Rust installer size predictions.
- Tree-sitter 0.27.0 with the C++ 0.23.4 grammar parsed the fixture in 0.3114 ms. A correctly described replacement of `max_of` by `min_of` produced the expected symbol in 0.0206 ms. These are single observations only. The grammar does not provide a complete semantic symbol table.

A [second full run](optional-repeat.json) on f189dbca5fa7ef91eb620c11f98328a4f00dcc60 used the final driver. Quality and deletion outcomes were unchanged. Under lower contention the warm P95 values were 0.0406 ms for FTS5, 0.0219 ms for Tantivy, 0.0047 ms for exact dense, 0.1196 ms for Qdrant Edge, 4.0264 ms for LanceDB and 0.0040 ms for fusion alone. Both runs are retained. This spread is one reason to avoid ranking the stores on this dataset.

## Reproduce

Use an isolated Python 3.12 environment, stable CPU supporting AVX2, Windows x64 and the repository root. Install the research dependencies only in that environment. Put [the pinned model](https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2/tree/e8f8c211226b894fcb81acc59f3b34ba3efd5f42) files `onnx/model_quint8_avx2.onnx` and `tokenizer.json` side by side under `target/p2-model`. Both hashes are checked before inference. Setup requires obtaining these artifacts separately. No model is redistributed.

```powershell
uv venv --python 3.12 target/p2
uv pip install --only-binary :all: --python target/p2/Scripts/python.exe psutil==7.2.2 numpy==2.5.5 tantivy==0.27.0 tree-sitter==0.27.0 tree-sitter-cpp==0.23.4 onnxruntime==1.32.0 qdrant-edge-py==0.9.0 tokenizers==0.22.2 lancedb==0.42.1 pyarrow==26.0.1
target/p2/Scripts/python.exe -X utf8 scripts/optional-retrieval.py target/optional-run.json
```

## Decision

Keep the current bounded Rust text catalog. Tree-sitter is a candidate for opt-in code structure after per-grammar review. Prefer an exact vector scan for tiny authorized collections in future experiments. Larger corpora need update, recovery, abstention, latency and disk measurements before choosing a durable vector store. Qdrant Edge and LanceDB both have Rust integration paths. The former requires a shard lifecycle, while the latter brings Arrow and table versioning. Tantivy needs a language-appropriate tokenizer and a retention policy. Rust ONNX integration still needs a supported binary distribution strategy. The upstream projects and model have separate license terms. The Python measurements grant no redistribution approval.
