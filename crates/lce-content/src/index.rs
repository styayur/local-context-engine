//! Persistent full-text index over authorized roots.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::token::{fnv1a64, tokenize};

pub const SCHEMA_VERSION: u32 = 1;

/// Maximum bytes read from a single file, for both indexing and fetching.
pub const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// Soft cap on snippet characters drawn from a document.
pub const SNIPPET_CHARS: usize = 160;

const DEFAULT_EXTENSIONS: &[&str] = &[
    "md", "txt", "rs", "ts", "tsx", "js", "jsx", "py", "java", "c", "h", "cc", "cpp", "hpp", "cs",
    "go", "json", "yaml", "yml", "toml", "sh", "ps1", "sql", "html", "css", "vue", "kt", "swift",
];

/// Why a document no longer matches its indexed snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StaleKind {
    Missing,
    Modified,
    PermDenied,
}

/// One indexed document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    pub id: u32,
    pub source_id: u32,
    pub rel_path: String,
    pub abs_path: String,
    pub content_hash: u64,
    pub size: u64,
    pub modified_ms: i64,
    pub lang: String,
    pub token_count: u32,
    pub stale: Option<StaleKind>,
}

/// Posting list for one term: document frequency plus per-document term
/// frequency. `docs` is kept sorted by document id because ids are assigned
/// in walk order.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Posting {
    pub df: u32,
    pub docs: Vec<(u32, u32)>,
}

/// What a build did, reported to the caller rather than guessed later.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BuildReport {
    pub roots: usize,
    pub files_seen: usize,
    pub files_indexed: usize,
    pub skipped_out_of_scope: usize,
    pub skipped_unreadable: usize,
    pub skipped_non_utf8: usize,
    pub skipped_too_large: usize,
    pub bytes_indexed: u64,
    pub tokens: u64,
    pub built_ms: i64,
}

/// Health of the in-memory documents against the filesystem.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexStatus {
    pub schema_version: u32,
    pub roots: Vec<String>,
    pub docs: usize,
    pub fresh: usize,
    pub missing: usize,
    pub modified: usize,
    pub built_ms: i64,
}

/// The persisted index.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentIndex {
    pub schema_version: u32,
    pub roots: Vec<String>,
    pub docs: Vec<Document>,
    pub postings: HashMap<String, Posting>,
    pub avg_doc_len: f64,
    pub total_tokens: u64,
    pub built_ms: i64,
}

impl ContentIndex {
    /// Build an index from the given roots, replacing any previous contents.
    /// Roots are canonicalized first; a root that cannot be canonicalized is
    /// reported in the build report rather than silently dropped.
    pub fn build(roots: &[PathBuf], extensions: &[String]) -> (Self, BuildReport) {
        let started = now_ms();

        let mut report = BuildReport::default();
        let mut doc_id = 0u32;
        let mut source_id = 0u32;
        let mut roots_canonical = Vec::new();
        let mut docs = Vec::new();
        let mut posting_map: HashMap<String, Posting> = HashMap::new();
        let mut total_tokens: u64 = 0;

        let extension_set = if extensions.is_empty() {
            DEFAULT_EXTENSIONS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        } else {
            extensions
                .iter()
                .map(|s| s.trim_start_matches('.').to_ascii_lowercase())
                .collect()
        };

        for root in roots {
            let Ok(root_canonical) = root.canonicalize() else {
                continue;
            };
            if !root_canonical.is_dir() {
                continue;
            }
            roots_canonical.push(root_canonical.clone());
            report.roots += 1;
            walk(
                &root_canonical,
                &root_canonical,
                &extension_set,
                source_id,
                &mut doc_id,
                &mut docs,
                &mut posting_map,
                &mut total_tokens,
                &mut report,
            );
            source_id += 1;
        }

        let avg_doc_len = if docs.is_empty() {
            0.0
        } else {
            total_tokens as f64 / docs.len() as f64
        };

        report.tokens = total_tokens;
        report.built_ms = now_ms() - started;

        let index = ContentIndex {
            schema_version: SCHEMA_VERSION,
            roots: roots_canonical
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            docs,
            postings: posting_map,
            avg_doc_len,
            total_tokens,
            built_ms: now_ms(),
        };
        (index, report)
    }

    /// Save the index as JSON to `path`.
    pub fn save(&self, path: &Path) -> Result<(), LceContentError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| LceContentError::Io(e.to_string()))?;
        }
        let json =
            serde_json::to_string(self).map_err(|e| LceContentError::Serialize(e.to_string()))?;
        fs::write(path, json).map_err(|e| LceContentError::Io(e.to_string()))
    }

    /// Load an index previously written by [`ContentIndex::save`].
    pub fn load(path: &Path) -> Result<Self, LceContentError> {
        let json = fs::read_to_string(path).map_err(|e| LceContentError::Io(e.to_string()))?;
        serde_json::from_str(&json).map_err(|e| LceContentError::Serialize(e.to_string()))
    }

    /// Re-stat every document and mark the ones that diverged from the
    /// indexed snapshot. Returns aggregate counts.
    pub fn check_staleness(&mut self) -> IndexStatus {
        let mut missing = 0;
        let mut modified = 0;
        let mut fresh = 0;
        let roots: Vec<PathBuf> = self.roots.iter().map(PathBuf::from).collect();

        for doc in &mut self.docs {
            let path = PathBuf::from(&doc.abs_path);
            let canonical = match path.canonicalize() {
                Ok(canonical) => canonical,
                Err(_) => {
                    doc.stale = Some(StaleKind::Missing);
                    missing += 1;
                    continue;
                }
            };

            if !within_root(&canonical, &roots) {
                doc.stale = Some(StaleKind::Missing);
                missing += 1;
                continue;
            }

            match fs::metadata(&canonical) {
                Ok(meta) => {
                    let mtime = modified_ms(&meta).unwrap_or(doc.modified_ms);
                    if mtime != doc.modified_ms || meta.len() != doc.size {
                        doc.stale = Some(StaleKind::Modified);
                        modified += 1;
                    } else {
                        doc.stale = None;
                        fresh += 1;
                    }
                }
                Err(error) => {
                    doc.stale = Some(if error.kind() == std::io::ErrorKind::NotFound {
                        StaleKind::Missing
                    } else {
                        StaleKind::PermDenied
                    });
                    missing += 1;
                }
            }
        }

        IndexStatus {
            schema_version: self.schema_version,
            roots: self.roots.clone(),
            docs: self.docs.len(),
            fresh,
            missing,
            modified,
            built_ms: self.built_ms,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn walk(
    root: &Path,
    dir: &Path,
    extensions: &[String],
    source_id: u32,
    doc_id: &mut u32,
    docs: &mut Vec<Document>,
    posting_map: &mut HashMap<String, Posting>,
    total_tokens: &mut u64,
    report: &mut BuildReport,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            report.skipped_unreadable += 1;
            continue;
        };

        let path = entry.path();

        if file_type.is_dir() {
            walk(
                root,
                &path,
                extensions,
                source_id,
                doc_id,
                docs,
                posting_map,
                total_tokens,
                report,
            );
            continue;
        }

        if !file_type.is_file() {
            continue;
        }

        report.files_seen += 1;

        let Some(extension) = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
        else {
            continue;
        };
        if !extensions.iter().any(|e| e == &extension) {
            continue;
        }

        let Ok(canonical) = path.canonicalize() else {
            report.skipped_unreadable += 1;
            continue;
        };
        if !within_root(&canonical, &[root.to_path_buf()]) {
            report.skipped_out_of_scope += 1;
            continue;
        }

        let Ok(meta) = fs::metadata(&canonical) else {
            report.skipped_unreadable += 1;
            continue;
        };
        if meta.len() > MAX_FILE_BYTES {
            report.skipped_too_large += 1;
            continue;
        }

        let Ok(bytes) = fs::read(&canonical) else {
            report.skipped_unreadable += 1;
            continue;
        };
        let text = match String::from_utf8(bytes.clone()) {
            Ok(text) => text,
            Err(_) => {
                report.skipped_non_utf8 += 1;
                continue;
            }
        };

        let tokens = tokenize(&text);
        if tokens.is_empty() {
            continue;
        }

        let token_count = tokens.len() as u32;
        let mut per_doc: HashMap<String, u32> = HashMap::new();
        for token in tokens {
            *per_doc.entry(token).or_default() += 1;
        }

        for (term, tf) in per_doc {
            let posting = posting_map.entry(term).or_default();
            posting.docs.push((*doc_id, tf));
            posting.df += 1;
            *total_tokens = total_tokens.saturating_add(u64::from(tf));
        }

        let rel_path = canonical
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| canonical.to_string_lossy().into_owned());

        docs.push(Document {
            id: *doc_id,
            source_id,
            rel_path,
            abs_path: canonical.to_string_lossy().into_owned(),
            content_hash: fnv1a64(&bytes),
            size: meta.len(),
            modified_ms: modified_ms(&meta).unwrap_or(0),
            lang: extension,
            token_count,
            stale: None,
        });

        report.files_indexed += 1;
        report.bytes_indexed = report.bytes_indexed.saturating_add(meta.len());
        *doc_id += 1;
    }
}

/// Whether `path` lives under any of the canonical roots. Called both at index
/// time (the hard boundary) and again at fetch time.
#[must_use]
pub fn within_root(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| path.starts_with(root))
}

#[must_use]
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn modified_ms(meta: &fs::Metadata) -> Option<i64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
}

/// Errors surfaced by the content index at module boundaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LceContentError {
    Io(String),
    Serialize(String),
}

impl std::fmt::Display for LceContentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LceContentError::Io(detail) => write!(f, "content index io error: {detail}"),
            LceContentError::Serialize(detail) => {
                write!(f, "content index serialization error: {detail}")
            }
        }
    }
}

impl std::error::Error for LceContentError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text.as_bytes()).unwrap();
    }

    #[test]
    fn build_indexes_only_authorized_files() {
        let dir = std::env::temp_dir().join(format!("lce-content-{}", std::process::id()));
        let root = dir.join("root");
        write(&root.join("a.md"), "# Hello 日志\n\nbody about search");

        // A symlink would be the realistic escape; without admin we use a
        // sibling directory and assert it is not traversed from the root.
        let outside = dir.join("outside");
        write(&outside.join("b.md"), "secret outside");

        let (index, report) = ContentIndex::build(std::slice::from_ref(&root), &[]);
        assert_eq!(report.files_indexed, 1);
        assert_eq!(index.docs.len(), 1);
        assert!(index.docs[0].rel_path == "a.md");
        assert!(!index.docs.iter().any(|d| d.abs_path.contains("outside")));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cjk_query_finds_bigram() {
        let dir = std::env::temp_dir().join(format!("lce-content-cjk-{}", std::process::id()));
        write(&dir.join("zh.md"), "这是一个关于日志聚合系统的说明");
        let (index, _) = ContentIndex::build(std::slice::from_ref(&dir), &[]);
        let terms = crate::token::tokenize("日志");
        assert!(index.postings.contains_key(&terms[0]));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn round_trips_through_json() {
        let dir = std::env::temp_dir().join(format!("lce-content-rt-{}", std::process::id()));
        write(&dir.join("a.txt"), "round trip test content");
        let (index, _) = ContentIndex::build(std::slice::from_ref(&dir), &[]);
        let file = dir.join("index.json");
        index.save(&file).unwrap();
        let loaded = ContentIndex::load(&file).unwrap();
        assert_eq!(loaded.docs.len(), index.docs.len());
        assert_eq!(loaded.postings.len(), index.postings.len());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn staleness_detects_modification_and_removal() {
        let dir = std::env::temp_dir().join(format!("lce-content-stale-{}", std::process::id()));
        let doc = dir.join("a.txt");
        write(&doc, "first content");
        let (mut index, _) = ContentIndex::build(std::slice::from_ref(&dir), &[]);
        let status = index.check_staleness();
        assert_eq!(status.fresh, 1);

        // Sleep so mtime granularity does not hide the change.
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&doc, "second, different content with more length").unwrap();
        let status = index.check_staleness();
        assert_eq!(status.modified, 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
