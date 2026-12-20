//! Local content index: text extraction and BM25 full-text search over
//! authorized roots, with provenance and a fail-closed fetch boundary.

pub mod catalog;
#[cfg(feature = "experiments")]
pub mod index;
#[cfg(feature = "experiments")]
pub mod search;
pub mod token;

#[cfg(feature = "experiments")]
pub use index::{
    within_root, BuildReport, ContentIndex, Document, IndexStatus, LceContentError, Posting,
    StaleKind, MAX_FILE_BYTES, SCHEMA_VERSION, SNIPPET_CHARS,
};
#[cfg(feature = "experiments")]
pub use search::{fetch, search, FetchError, FetchResult, Hit, Snippet};
pub use token::{fnv1a64, tokenize};
