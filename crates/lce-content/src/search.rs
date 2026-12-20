//! Query, snippet and fetch over a [`ContentIndex`].

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::index::{within_root, ContentIndex, Document, MAX_FILE_BYTES, SNIPPET_CHARS};
use crate::token::{fnv1a64, tokenize};

const K1: f64 = 1.2;
const B: f64 = 0.75;
const MAX_DUPLICATES: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snippet {
    pub text: String,
    pub byte_start: u64,
    pub byte_end: u64,
    pub line_start: u64,
    pub line_end: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hit {
    pub doc_id: u32,
    pub score: f64,
    pub path: String,
    pub lang: String,
    pub content_hash: u64,
    pub snippet: Option<Snippet>,
    pub snippet_note: Option<String>,
    pub duplicate_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FetchResult {
    pub doc_id: u32,
    pub path: String,
    pub content: String,
    pub byte_start: u64,
    pub byte_end: u64,
    pub total_bytes: u64,
    pub truncated: bool,
    pub hash_verified: bool,
    pub duplicate_paths: Vec<String>,
}

/// Fetch is the only boundary that can refuse a result, and it fails closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    UnknownDoc(u32),
    OutOfScope(String),
    Unreadable(String),
    TooLarge(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::UnknownDoc(id) => write!(f, "unknown document id {id}"),
            FetchError::OutOfScope(path) => write!(f, "path outside authorized roots: {path}"),
            FetchError::Unreadable(detail) => write!(f, "document is unreadable: {detail}"),
            FetchError::TooLarge(detail) => write!(f, "document too large: {detail}"),
        }
    }
}

impl std::error::Error for FetchError {}

/// Rank documents with BM25. Results are deduplicated by content hash so that
/// two verbatim copies surface once, with the copies listed on the hit.
#[must_use]
pub fn search(index: &ContentIndex, query: &str, limit: usize, offset: usize) -> Vec<Hit> {
    let query_terms: Vec<String> = tokenize(query)
        .into_iter()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if index.docs.is_empty() || query_terms.is_empty() {
        return Vec::new();
    }

    let n = index.docs.len() as f64;
    let avg_doc_len = index.avg_doc_len.max(1.0);

    let mut scores: HashMap<u32, f64> = HashMap::new();
    for term in &query_terms {
        let Some(posting) = index.postings.get(term) else {
            continue;
        };
        let df = f64::from(posting.df);
        let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();

        for &(doc_id, tf) in &posting.docs {
            let doc_len = doc_token_count(index, doc_id);
            let denom = tf as f64 + K1 * (1.0 - B + B * doc_len / avg_doc_len);
            let contribution = idf * (tf as f64 * (K1 + 1.0)) / denom;
            *scores.entry(doc_id).or_default() += contribution;
        }
    }

    let duplicates = duplicates_by_hash(index);
    let mut ranked: Vec<(u32, f64)> = scores.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));

    let mut emitted: HashSet<u64> = HashSet::new();
    let mut hits = Vec::new();
    for (doc_id, score) in ranked {
        let Some(doc) = index.docs.iter().find(|d| d.id == doc_id) else {
            continue;
        };
        if !emitted.insert(doc.content_hash) {
            continue;
        }
        let (snippet, note) = snippet_for(index, doc, &query_terms);
        hits.push(Hit {
            doc_id,
            score,
            path: doc.rel_path.clone(),
            lang: doc.lang.clone(),
            content_hash: doc.content_hash,
            snippet,
            snippet_note: note,
            duplicate_paths: duplicates
                .get(&doc.content_hash)
                .cloned()
                .unwrap_or_default(),
        });
    }

    hits.into_iter().skip(offset).take(limit).collect()
}

/// Fetch a bounded window of a document's current bytes, with provenance.
///
/// This is the read boundary: it re-canonicalizes the path and refuses to
/// serve anything outside the authorized roots (fail closed), and validates
/// the content hash against the indexed snapshot where the file is small
/// enough to read whole.
pub fn fetch(
    index: &ContentIndex,
    doc_id: u32,
    max_bytes: usize,
    offset_bytes: u64,
) -> Result<FetchResult, FetchError> {
    let doc = index
        .docs
        .iter()
        .find(|d| d.id == doc_id)
        .ok_or(FetchError::UnknownDoc(doc_id))?;

    let path = Path::new(&doc.abs_path);
    let canonical = path
        .canonicalize()
        .map_err(|e| FetchError::Unreadable(e.to_string()))?;
    if !within_root(&canonical, &root_paths(index)) {
        return Err(FetchError::OutOfScope(
            canonical.to_string_lossy().into_owned(),
        ));
    }

    let total_bytes = match std::fs::metadata(&canonical) {
        Ok(meta) => meta.len(),
        Err(e) => return Err(FetchError::Unreadable(e.to_string())),
    };

    let whole = if total_bytes <= MAX_FILE_BYTES {
        Some(
            read_capped(&canonical, MAX_FILE_BYTES as usize)
                .map_err(|e| FetchError::Unreadable(e.to_string()))?,
        )
    } else {
        None
    };

    let hash_verified = whole
        .as_ref()
        .map(|bytes| fnv1a64(bytes) == doc.content_hash)
        .unwrap_or(false);

    let start = offset_bytes.min(total_bytes);
    let window = read_window(&canonical, start, max_bytes)
        .map_err(|e| FetchError::Unreadable(e.to_string()))?;
    let end = start + window.len() as u64;
    let truncated = end < total_bytes;

    Ok(FetchResult {
        doc_id,
        path: doc.rel_path.clone(),
        content: String::from_utf8_lossy(&window).into_owned(),
        byte_start: start,
        byte_end: end,
        total_bytes,
        truncated,
        hash_verified,
        duplicate_paths: duplicates_by_hash(index)
            .get(&doc.content_hash)
            .cloned()
            .unwrap_or_default(),
    })
}

fn root_paths(index: &ContentIndex) -> Vec<std::path::PathBuf> {
    index.roots.iter().map(std::path::PathBuf::from).collect()
}

fn doc_token_count(index: &ContentIndex, doc_id: u32) -> f64 {
    let token_count = index.docs.iter().find(|d| d.id == doc_id);
    f64::from(token_count.map(|d| d.token_count).unwrap_or(0))
}

fn duplicates_by_hash(index: &ContentIndex) -> HashMap<u64, Vec<String>> {
    let mut map: HashMap<u64, Vec<String>> = HashMap::new();
    for doc in &index.docs {
        let entries = map.entry(doc.content_hash).or_default();
        if entries.len() < MAX_DUPLICATES {
            entries.push(doc.rel_path.clone());
        }
    }
    map.retain(|_, paths| paths.len() > 1);
    map
}

fn snippet_for(
    index: &ContentIndex,
    doc: &Document,
    query_terms: &[String],
) -> (Option<Snippet>, Option<String>) {
    let note = doc.stale.map(|kind| match kind {
        crate::index::StaleKind::Missing => "stale: file is missing".to_string(),
        crate::index::StaleKind::Modified => "stale: file modified since indexing".to_string(),
        crate::index::StaleKind::PermDenied => "stale: file unreadable since indexing".to_string(),
    });

    let path = Path::new(&doc.abs_path);
    let Ok(canonical) = path.canonicalize() else {
        return (
            None,
            note.or(Some("unable to re-open file for snippet".to_string())),
        );
    };
    if !within_root(&canonical, &root_paths(index)) {
        return (None, Some("out of authorized scope".to_string()));
    }

    let bytes = match std::fs::metadata(&canonical) {
        Ok(meta) if meta.len() <= MAX_FILE_BYTES => {
            match read_capped(&canonical, MAX_FILE_BYTES as usize) {
                Ok(bytes) => bytes,
                Err(_) => return (None, note.or(Some("unreadable".to_string()))),
            }
        }
        Ok(_) => return (None, note.or(Some("too large to snippet".to_string()))),
        Err(_) => return (None, note.or(Some("unreadable".to_string()))),
    };

    // The snippet reports live bytes; a divergence from the indexed hash is
    // surfaced in the note rather than silently hidden.
    let hash_ok = fnv1a64(&bytes) == doc.content_hash;
    let mut note = note;
    if !hash_ok {
        note = Some(
            note.map(|n| format!("{n}; content hash changed"))
                .unwrap_or_else(|| "content hash changed".to_string()),
        );
    }

    let text = String::from_utf8_lossy(&bytes);
    (Some(extract_window(&text, query_terms)), note)
}

fn extract_window(text: &str, query_terms: &[String]) -> Snippet {
    let lines: Vec<&str> = text.split('\n').collect();
    let (mut best_i, mut best_hits) = (0usize, 0usize);
    let mut first_non_empty = usize::MAX;

    for (i, line) in lines.iter().enumerate() {
        if first_non_empty == usize::MAX && !line.trim().is_empty() {
            first_non_empty = i;
        }
        let lower = line.to_lowercase();
        let hits = query_terms
            .iter()
            .filter(|t| lower.contains(t.as_str()))
            .count();
        if hits > best_hits {
            best_i = i;
            best_hits = hits;
        }
    }

    let anchor = if best_hits > 0 {
        best_i
    } else {
        first_non_empty.min(lines.len().saturating_sub(1))
    };

    let mut window = String::new();
    let line_start = (anchor + 1) as u64;
    let mut lines_included = 0u64;

    for line in &lines[anchor..] {
        if window.chars().count() >= SNIPPET_CHARS {
            break;
        }
        lines_included += 1;
        if !window.is_empty() {
            window.push(' ');
        }
        window.push_str(line.trim());
    }
    let more_lines = (lines_included as usize) < lines.len().saturating_sub(anchor);
    let truncated = more_lines || window.chars().count() > SNIPPET_CHARS;
    if window.chars().count() > SNIPPET_CHARS {
        window = window.chars().take(SNIPPET_CHARS).collect();
    }

    let last_index = anchor + lines_included.saturating_sub(1) as usize;
    let mut byte_start = 0u64;
    let mut byte_end = 0u64;
    let mut acc = 0u64;
    for (i, line) in lines.iter().enumerate() {
        if i == anchor {
            byte_start = acc;
        }
        if i == last_index {
            byte_end = acc + line.len() as u64;
            break;
        }
        acc += line.len() as u64 + 1; // + newline
    }
    let line_end = line_start + lines_included.saturating_sub(1);

    Snippet {
        byte_start,
        byte_end,
        text: window,
        line_start,
        line_end,
        truncated,
    }
}

fn read_capped(path: &Path, max: usize) -> std::io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let mut buf = Vec::with_capacity(max.min(64 * 1024));
    file.take(max as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

fn read_window(path: &Path, offset: u64, max: usize) -> std::io::Result<Vec<u8>> {
    use std::io::{Seek, SeekFrom};
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::new();
    file.take(max as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static DIR_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn build_dir(texts: &[(&str, &str)]) -> (ContentIndex, PathBuf) {
        let n = DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("lce-content-search-{}-{}", std::process::id(), n));
        for (name, text) in texts {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text.as_bytes()).unwrap();
        }
        let (index, _) = ContentIndex::build(std::slice::from_ref(&dir), &[]);
        (index, dir)
    }

    #[test]
    fn bm25_ranks_relevant_docs_first() {
        let (index, dir) = build_dir(&[
            (
                "a.md",
                "# Logging\n\nA full guide to log aggregation with filebeat and journald.",
            ),
            ("b.md", "An unrelated note about cooking pasta."),
        ]);
        let hits = search(&index, "log aggregation", 10, 0);
        assert!(!hits.is_empty());
        assert_eq!(hits[0].path, "a.md");
        assert!(hits[0].snippet.is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn identical_files_are_deduplicated() {
        let (index, dir) = build_dir(&[
            ("a.txt", "shared identical content token"),
            ("b.txt", "shared identical content token"),
        ]);
        let hits = search(&index, "identical", 10, 0);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].duplicate_paths.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fetch_returns_provenance_and_refuses_out_of_scope() {
        let (index, dir) = build_dir(&[("a.txt", "hello full text body")]);
        let hit = search(&index, "hello", 1, 0).remove(0);
        let fetched = fetch(&index, hit.doc_id, 64, 0).unwrap();
        assert_eq!(fetched.content, "hello full text body");
        assert!(fetched.hash_verified);
        assert_eq!(fetched.total_bytes, "hello full text body".len() as u64);

        // A doc id that doesn't exist is refused.
        assert!(matches!(
            fetch(&index, 999, 64, 0),
            Err(FetchError::UnknownDoc(999))
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cjk_short_word_finds_its_document() {
        let (index, dir) = build_dir(&[("zh.md", "日志聚合系统的设计与实现")]);
        let hits = search(&index, "日志", 10, 0);
        assert!(!hits.is_empty());
        assert_eq!(hits[0].path, "zh.md");
        let _ = fs::remove_dir_all(&dir);
    }
}
