# Retrieval experiments A/B/C/D — frozen run 2026-12-13

Model-free comparison over a frozen corpus: no vector database, no remote
model, no network. The "semantic" signal in the hybrid variants is an exact
cosine scan over sparse hashed character-bigram vectors.

- Harness: `cargo run -p lce-benchmarks --bin retrieval_experiments`
- Branches: builds on `feat/content-retrieval-slice` (needs `lce-content`)

## Variants

| Variant | Ranking | Evidence assembly |
|---|---|---|
| A | BM25 | plain top-5 |
| B | BM25 | budget assembly |
| C | BM25 + bigram cosine | plain top-5 |
| D | BM25 + bigram cosine | budget assembly |

Budget assembly: walk the ranking, skip stale docs and content-hash
duplicates, stop at 3 documents or 2000 bytes, whichever comes first.

## Corpus and qrels

`retrieval/corpus/` holds 9 committed files across two fake repos;
`retrieval/queries.json` freezes 8 queries with relevance labels. Categories:
Chinese short word (`q1`), cross-lingual CN-EN (`q2`), symbol-stripped token
(`q3`), lexical variation (`q4`), cross-repo duplicate (`q5`), stale/deleted
(`q6`), unknown symbol (`q7`), true synonym with no lexical overlap (`q8`).

The experiment copies the corpus to a temp dir, indexes the copy, then
deletes `repo-a/deleted.md` and re-checks staleness, so the committed corpus
is never mutated.

## Result (transcript)

```text
documents:   9

q1           cjk-short        A: bm25 + plain    repo-a/notes.md
q1                           B/C/D                repo-a/notes.md
q2           cross-lingual    A/B                 repo-a/notes.md
q2                           C: hybrid + plain   notes.md, deleted.md, pasta.txt, deploy.md, config.json
q2                           D: hybrid + budget  notes.md, pasta.txt, deploy.md
q3           symbols          A/B/C/D             repo-a/code.cpp
q4           lexical-variation A/B/C/D            repo-a/auth.md
q5           cross-repo-dup    A/C                dup.txt (x2) ...
q5                           B/D: budget         repo-a/dup.txt (deduplicated)
q6           stale-deleted    A/C: plain         repo-a/deleted.md (surfaces stale doc)
q6                           B/D: budget         ∅ (skips stale)
q7           unknown-symbol   A/B/C/D             config.json top-1
q8           synonym-miss     A/B/C/D             ∅ (no lexical overlap)

aggregate over queries with non-empty qrels:
variant             success@1   recall@5        mrr
A: bm25 + plain         1.000      1.000      1.000
B: bm25 + budget        1.000      0.917      1.000
C: hybrid + plain       1.000      1.000      1.000
D: hybrid + budget      1.000      0.917      1.000
```

## Conclusions

1. On this 9-document corpus BM25 already achieves success@1 = recall@5 =
   MRR = 1.0 on the non-empty qrels, so there is no headroom for the hybrid to
   improve; it only adds noise below rank 1 (see `q2`, `q5`, `q7`).
2. Budget assembly is the real differentiator: it de-duplicates cross-repo
   copies (`q5`) and refuses stale/deleted documents (`q6`). The `recall@5`
   drop from 1.000 to 0.917 is an artifact of counting the two identical dup
   files as two relevant paths; a content-level metric would report no loss.
3. Model-free bigram cosine gives nothing over BM25 here. True synonyms with
   no shared characters (`q8`, `待办清单` ↔ nothing) stay unretrievable without
   embeddings or a thesaurus.

Decision for v1.0: keep BM25 + byte-budget association as shipped in
`feat/content-retrieval-slice`; do not add the model-free hybrid. Optional
semantic retrieval remains gated on a future embedding source, and this
corpus gives no empirical reason to pull it into v1.0.