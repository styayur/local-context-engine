//! Retrieval experiments A/B/C/D over a frozen corpus, model-free.
//!
//! A = BM25 + plain top-k
//! B = BM25 + budget evidence assembly (content-hash dedup, stale skip, byte budget)
//! C = hybrid (BM25 + model-free n-gram hash vector scan) + plain
//! D = hybrid + budget assembly
//!
//! The frozen corpus and qrels live under `crates/benchmarks/retrieval/`.
//! Everything is deterministic and offline: the "semantic" signal is an exact
//! cosine scan over 1024-dim hashed character bigram vectors, no vector DB,
//! no model.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use lce_content::{ContentIndex, Document};
use serde::Deserialize;

const K1: f64 = 1.2;
const B: f64 = 0.75;
const PLAIN_K: usize = 5;
const BUDGET_DOCS: usize = 3;
const BUDGET_BYTES: usize = 2000;
const HYBRID_BM25_WEIGHT: f64 = 0.7;

#[derive(Debug, Deserialize)]
struct QuerySet {
    queries: Vec<Query>,
}

#[derive(Debug, Deserialize)]
struct Query {
    id: String,
    category: String,
    text: String,
    relevant: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Variant {
    A,
    B,
    C,
    D,
}

impl Variant {
    const ALL: [Variant; 4] = [Variant::A, Variant::B, Variant::C, Variant::D];

    fn name(self) -> &'static str {
        match self {
            Variant::A => "A: bm25 + plain",
            Variant::B => "B: bm25 + budget",
            Variant::C => "C: hybrid + plain",
            Variant::D => "D: hybrid + budget",
        }
    }
}

type Scores = HashMap<u32, f64>;
type SparseVec = HashMap<u64, f32>;

static DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_copy_of(source: &Path) -> PathBuf {
    let n = DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dest = std::env::temp_dir().join(format!("lce-retrieval-exp-{}-{}", std::process::id(), n));
    copy_tree(source, &dest);
    dest
}

fn copy_tree(source: &Path, dest: &Path) {
    fs::create_dir_all(dest).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = dest.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn main() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("retrieval/corpus");
    let queries_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("retrieval/queries.json");

    let query_set: QuerySet =
        serde_json::from_str(&fs::read_to_string(&queries_path).expect("qrels file readable"))
            .expect("qrels parse");

    // Work on a copy so the frozen corpus is never mutated by the experiment.
    let work = temp_copy_of(&corpus);
    let (mut index, report) = ContentIndex::build(std::slice::from_ref(&work), &[]);
    assert!(report.files_indexed > 0, "corpus produced no documents");

    let vectors = build_vectors(&index);

    // Simulate the stale/deleted scenario before evaluation so every variant
    // sees the same divergence between index and filesystem.
    fs::remove_file(work.join("repo-a/deleted.md")).ok();
    index.check_staleness();

    println!("corpus root: {}", corpus.display());
    println!("work copy:   {}", work.display());
    println!("documents:   {}", index.docs.len());
    let _ = fs::remove_dir_all(&work);
    println!();
    println!(
        "{:<12} {:<16} {:<18} retrieved",
        "query", "category", "variant"
    );
    println!("{}", "-".repeat(88));

    let mut totals: HashMap<Variant, (f64, f64, f64, usize)> = HashMap::new();

    for query in &query_set.queries {
        let relevant: HashSet<&str> = query.relevant.iter().map(String::as_str).collect();

        for &variant in &Variant::ALL {
            let ranked = rank(&index, &vectors, query.text.as_str(), variant);
            let paths: Vec<String> = ranked.iter().map(|doc| doc.rel_path.clone()).collect();
            println!(
                "{:<12} {:<16} {:<18} {}",
                query.id,
                query.category,
                variant.name(),
                joined(&paths)
            );

            if !relevant.is_empty() {
                let success1 = ranked
                    .first()
                    .is_some_and(|doc| relevant.contains(doc.rel_path.as_str()))
                    as u32 as f64;
                let recall = recall_at(&ranked, &relevant, PLAIN_K);
                let rr = reciprocal_rank(&ranked, &relevant);
                let entry = totals.entry(variant).or_insert((0.0, 0.0, 0.0, 0));
                entry.0 += success1;
                entry.1 += recall;
                entry.2 += rr;
                entry.3 += 1;
            }
        }
        println!();
    }

    println!("{}", "-".repeat(88));
    println!("aggregate over queries with non-empty qrels:");
    println!(
        "{:<18} {:>10} {:>10} {:>10}",
        "variant", "success@1", "recall@5", "mrr"
    );
    for &variant in &Variant::ALL {
        if let Some((s1, rec, rr, n)) = totals.get(&variant) {
            let count = *n as f64;
            println!(
                "{:<18} {:>10.3} {:>10.3} {:>10.3}",
                variant.name(),
                s1 / count,
                rec / count,
                rr / count
            );
        }
    }
}

fn rank(
    index: &ContentIndex,
    vectors: &[(u32, SparseVec)],
    query: &str,
    variant: Variant,
) -> Vec<Document> {
    let bm25 = bm25_scores(index, query);
    let hybrid = match variant {
        Variant::C | Variant::D => hybrid_scores(vectors, query, &bm25),
        _ => HashMap::new(),
    };
    let scores: &Scores = match variant {
        Variant::A | Variant::B => &bm25,
        Variant::C | Variant::D => &hybrid,
    };

    let mut ordered: Vec<u32> = scores.keys().copied().collect();
    ordered.sort_by(|&a, &b| scores[&b].total_cmp(&scores[&a]).then(a.cmp(&b)));

    match variant {
        Variant::A | Variant::C => ordered
            .into_iter()
            .take(PLAIN_K)
            .map(|id| doc_of(index, id))
            .collect(),
        Variant::B | Variant::D => assemble(index, ordered),
    }
}

fn assemble(index: &ContentIndex, ordered: Vec<u32>) -> Vec<Document> {
    let mut emitted_hashes: HashSet<u64> = HashSet::new();
    let mut emitted_bytes = 0usize;
    let mut out = Vec::new();

    for id in ordered {
        let Some(doc) = doc_opt(index, id) else {
            continue;
        };
        if doc.stale.is_some() {
            continue;
        }
        if !emitted_hashes.insert(doc.content_hash) {
            continue;
        }
        if out.len() >= BUDGET_DOCS
            || emitted_bytes.saturating_add(doc.size as usize) > BUDGET_BYTES
        {
            break;
        }
        emitted_bytes += doc.size as usize;
        out.push(doc);
    }
    out
}

fn doc_of(index: &ContentIndex, id: u32) -> Document {
    doc_opt(index, id).expect("ranked doc exists in index")
}

fn doc_opt(index: &ContentIndex, id: u32) -> Option<Document> {
    index.docs.iter().find(|d| d.id == id).cloned()
}

fn bm25_scores(index: &ContentIndex, query: &str) -> Scores {
    let query_terms: Vec<String> = lce_content::tokenize(query)
        .into_iter()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let n = index.docs.len() as f64;
    let avg = index.avg_doc_len.max(1.0);
    let mut scores = Scores::new();

    for term in &query_terms {
        let Some(posting) = index.postings.get(term) else {
            continue;
        };
        let df = f64::from(posting.df);
        let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
        for &(doc_id, tf) in &posting.docs {
            let doc_len = doc_token_len(index, doc_id);
            let denom = f64::from(tf) + K1 * (1.0 - B + B * doc_len / avg);
            *scores.entry(doc_id).or_default() += idf * (f64::from(tf) * (K1 + 1.0)) / denom;
        }
    }
    scores
}

fn doc_token_len(index: &ContentIndex, doc_id: u32) -> f64 {
    f64::from(
        index
            .docs
            .iter()
            .find(|d| d.id == doc_id)
            .map(|d| d.token_count)
            .unwrap_or(0),
    )
}

fn build_vectors(index: &ContentIndex) -> Vec<(u32, SparseVec)> {
    index
        .docs
        .iter()
        .filter_map(|doc| {
            let bytes = fs::read(&doc.abs_path).ok()?;
            let text = String::from_utf8_lossy(&bytes);
            Some((doc.id, ngram_vector(&text)))
        })
        .collect()
}

fn ngram_vector(text: &str) -> SparseVec {
    let compact: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut counts: SparseVec = SparseVec::new();
    for pair in compact.windows(2) {
        let key = lce_content::fnv1a64(format!("{}{}", pair[0], pair[1]).as_bytes());
        *counts.entry(key).or_insert(0.0) += 1.0;
    }
    let norm = counts.values().map(|c| c * c).sum::<f32>().sqrt().max(1.0);
    counts.values_mut().for_each(|c| *c /= norm);
    counts
}

fn hybrid_scores(vectors: &[(u32, SparseVec)], query: &str, bm25: &Scores) -> Scores {
    let qv = ngram_vector(query);
    let max_bm25 = bm25.values().copied().fold(0.0_f64, f64::max).max(1.0);

    let mut out = Scores::new();
    for (doc_id, dv) in vectors {
        let bm25_norm = bm25.get(doc_id).copied().unwrap_or(0.0) / max_bm25;
        let cosine = f64::from(dot(&qv, dv));
        let score = HYBRID_BM25_WEIGHT * bm25_norm + (1.0 - HYBRID_BM25_WEIGHT) * cosine;
        if score > 0.0 {
            out.insert(*doc_id, score);
        }
    }
    out
}

fn dot(a: &SparseVec, b: &SparseVec) -> f32 {
    let (small, large) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    small
        .iter()
        .map(|(key, weight)| large.get(key).copied().unwrap_or(0.0) * weight)
        .sum()
}

fn recall_at(ranked: &[Document], relevant: &HashSet<&str>, k: usize) -> f64 {
    if relevant.is_empty() {
        return 0.0;
    }
    let found = ranked
        .iter()
        .take(k)
        .filter(|doc| relevant.contains(doc.rel_path.as_str()))
        .count();
    found as f64 / relevant.len() as f64
}

fn reciprocal_rank(ranked: &[Document], relevant: &HashSet<&str>) -> f64 {
    ranked
        .iter()
        .position(|doc| relevant.contains(doc.rel_path.as_str()))
        .map(|pos| 1.0 / (pos as f64 + 1.0))
        .unwrap_or(0.0)
}

fn joined(paths: &[String]) -> String {
    if paths.is_empty() {
        "∅".to_string()
    } else {
        paths.join(", ")
    }
}
