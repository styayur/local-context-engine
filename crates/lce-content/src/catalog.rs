//! Session-only index. Source authorization is provided by the host, never by a tool.
use crate::tokenize;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::File,
    io::Read,
    os::windows::{ffi::OsStrExt, fs::MetadataExt, io::AsRawHandle},
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetFileInformationByHandle, GetFinalPathNameByHandleW, GetLongPathNameW,
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
};

const FILE_LIMIT: u64 = 512 * 1024;
const BYTE_LIMIT: u64 = 16 * 1024 * 1024;
const VISITS: usize = 8192;
const DOC_LIMIT: usize = 4096;
const TOKEN_LIMIT: usize = 500_000;

#[derive(Debug, Default, Serialize)]
pub struct Coverage {
    pub visited: usize,
    pub excluded: usize,
    pub unreadable: usize,
    pub bytes: u64,
    pub tokens: usize,
    pub truncated: bool,
    pub updated: usize,
    pub removed: usize,
}
#[derive(Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub directory: bool,
    pub git: bool,
    pub modified_ms: u64,
    pub bytes: u64,
}
#[derive(Debug, Default)]
pub struct Snapshot {
    pub roots: Vec<PathBuf>,
    pub entries: Vec<Entry>,
    pub report: Coverage,
}
#[derive(Debug)]
struct Text {
    body: String,
    terms: BTreeSet<String>,
    count: usize,
}
#[derive(Default, Debug)]
pub struct Catalog {
    docs: BTreeMap<PathBuf, Text>,
}
#[derive(Debug, Serialize)]
pub struct Match<'a> {
    pub path: &'a Path,
    pub line: usize,
    pub snippet: String,
    pub verified: bool,
    pub score: usize,
}

fn private(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with('.')
        || n.ends_with([' ', '.'])
        || n.chars().any(char::is_control)
        || [
            "password",
            "passwd",
            "secret",
            "credential",
            "token",
            "session",
            "cookie",
            "private",
            "id_rsa",
            "id_ed25519",
            "login data",
            "history",
            "keychain",
            "wallet",
            "apikey",
            "api_key",
            "oauth",
            "bearer",
        ]
        .iter()
        .any(|s| n.contains(s))
        || matches!(
            n.as_str(),
            "node_modules"
                | "vendor"
                | "appdata"
                | "user data"
                | "profiles"
                | "keyrings"
                | "ssh"
                | "keys"
                | "chrome"
                | "firefox"
                | "edge"
                | "brave"
                | "local storage"
                | "indexeddb"
                | "proc"
                | "windows"
                | "programdata"
                | "users"
        )
}
fn safe_root(path: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    let Component::Prefix(pre) = parts.next()? else {
        return None;
    };
    let Prefix::Disk(letter) = pre.kind() else {
        return None;
    };
    if parts.next() != Some(Component::RootDir) || path.parent().is_none() {
        return None;
    }
    let drive = [letter as u16, 58, 92, 0];
    // SAFETY: a NUL-terminated drive root.
    if unsafe { GetDriveTypeW(drive.as_ptr()) } != 3 {
        return None;
    }
    let mut cursor = PathBuf::from(format!("{}:\\", letter as char));
    for part in parts {
        let Component::Normal(name) = part else {
            return None;
        };
        let name = name.to_str()?;
        if name.contains(':')
            || (private(name) && !["users", "appdata"].contains(&name.to_lowercase().as_str()))
        {
            return None;
        }
        cursor.push(name);
        let meta = cursor.symlink_metadata().ok()?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
    }
    if cursor.components().count() < 3 || private(cursor.file_name()?.to_str()?) {
        return None;
    }
    let canonical = cursor.canonicalize().ok()?;
    let raw = canonical.to_str()?.strip_prefix(r"\\?\")?;
    // Windows may supply an 8.3 alias for TEMP. Resolve only that spelling,
    // retaining the original path's reparse checks and rejecting redirected paths.
    if !raw.eq_ignore_ascii_case(cursor.to_str()?) {
        let wide: Vec<_> = cursor.as_os_str().encode_wide().chain([0]).collect();
        let mut out = vec![0u16; 32768];
        // SAFETY: wide is terminated and out provides the full indicated capacity.
        let len =
            unsafe { GetLongPathNameW(wide.as_ptr(), out.as_mut_ptr(), out.len() as u32) } as usize;
        if len == 0
            || len >= out.len()
            || !raw.eq_ignore_ascii_case(&String::from_utf16(&out[..len]).ok()?)
        {
            return None;
        }
        for part in Path::new(raw).components() {
            if let Component::Normal(name) = part {
                let name = name.to_str()?;
                if private(name) && !["users", "appdata"].contains(&name.to_lowercase().as_str()) {
                    return None;
                }
            }
        }
        if private(canonical.file_name()?.to_str()?) {
            return None;
        }
    }
    Some(canonical)
}

// Verify the opened handle, including the final path and hardlink count, before reading.
// Re-opening after this check would let a rename redirect a verified read.
fn read(path: &Path, max: u64) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut name = vec![0u16; path.as_os_str().len().min(32767) + 2];
    let h = file.as_raw_handle();
    // SAFETY: file owns a live handle; both outputs point to writable storage.
    let len = unsafe {
        if GetFileInformationByHandle(h, &mut info) == 0 || info.nNumberOfLinks != 1 {
            return None;
        }
        GetFinalPathNameByHandleW(h, name.as_mut_ptr(), name.len() as u32, 0) as usize
    };
    if len == 0 || len >= name.len() || Path::new(&String::from_utf16(&name[..len]).ok()?) != path {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}
fn decode(bytes: &[u8]) -> Option<String> {
    let text = if bytes.starts_with(&[255, 254]) || bytes.starts_with(&[254, 255]) {
        if bytes.len() % 2 != 0 {
            return None;
        }
        let units = bytes[2..]
            .chunks_exact(2)
            .map(|c| {
                if bytes[0] == 255 {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect::<Vec<_>>();
        String::from_utf16(&units).ok()?
    } else {
        std::str::from_utf8(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes))
            .ok()?
            .to_owned()
    };
    (!text.contains('\0')).then_some(text)
}
fn sensitive(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    [
        "private key-----",
        "authorization:",
        "password",
        "passwd",
        "api_key",
        "api-key",
        "apikey",
        "secret",
        "access_token",
        "refresh_token",
        "ghp_",
        "github_pat_",
        "sk-proj-",
        "bearer ",
        "cookie:",
        "set-cookie",
        "aws_access_key_id",
    ]
    .iter()
    .any(|s| lower.contains(s))
}
fn rules(dir: &Path) -> Option<Gitignore> {
    let p = dir.join(".gitignore");
    let mut builder = GitignoreBuilder::new(dir);
    match p.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Ok(m) if m.is_file() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {
            for line in decode(&read(&p, 32 * 1024)?)?.lines() {
                builder.add_line(None, line).ok()?;
            }
        }
        _ => return None,
    }
    builder.build().ok()
}
fn eligible(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "md" | "txt"
            | "log"
            | "rs"
            | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "py"
            | "java"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "hpp"
            | "cs"
            | "go"
            | "json"
            | "yaml"
            | "yml"
            | "toml"
            | "sh"
            | "ps1"
            | "sql"
            | "html"
            | "css"
            | "vue"
            | "kt"
            | "swift"
            | "xml"
            | "ini"
            | "rb"
            | "zig"
            | "lua"
            | "gradle"
    )
}
impl Catalog {
    pub fn refresh(&mut self, roots: &[PathBuf], stop: &dyn Fn() -> bool) -> Snapshot {
        self.scan(roots, stop, true)
    }
    pub fn metadata(roots: &[PathBuf], stop: &dyn Fn() -> bool) -> Snapshot {
        Self::default().scan(roots, stop, false)
    }
    fn scan(&mut self, roots: &[PathBuf], stop: &dyn Fn() -> bool, read_text: bool) -> Snapshot {
        let mut snap = Snapshot::default();
        let mut keep = HashSet::new();
        for root in roots.iter().take(16) {
            if stop() {
                snap.report.truncated = true;
                break;
            }
            let Some(root) = safe_root(root) else {
                snap.report.unreadable += 1;
                continue;
            };
            if snap
                .roots
                .iter()
                .any(|other| root.starts_with(other) || other.starts_with(&root))
            {
                snap.report.excluded += 1;
                continue;
            }
            snap.roots.push(root.clone());
            self.walk(
                &root,
                &mut Vec::new(),
                &mut snap,
                &mut keep,
                stop,
                read_text,
            );
        }
        snap.report.truncated |= roots.len() > 16;
        snap.report.removed = self.docs.len().saturating_sub(keep.len());
        self.docs.retain(|k, _| keep.contains(k));
        snap
    }
    fn walk(
        &mut self,
        dir: &Path,
        stack: &mut Vec<Gitignore>,
        snap: &mut Snapshot,
        keep: &mut HashSet<PathBuf>,
        stop: &dyn Fn() -> bool,
        read_text: bool,
    ) {
        if stack.len() >= 24 || stop() {
            snap.report.truncated = true;
            return;
        }
        let Some(ignore) = rules(dir) else {
            snap.report.unreadable += 1;
            return;
        };
        let Ok(iter) = dir.read_dir() else {
            snap.report.unreadable += 1;
            return;
        };
        stack.push(ignore);
        let mut paths = Vec::new();
        for item in iter {
            if snap.report.visited >= VISITS || stop() {
                snap.report.truncated = true;
                break;
            }
            snap.report.visited += 1;
            match item {
                Ok(e) => paths.push((e.path(), e)),
                Err(_) => snap.report.unreadable += 1,
            }
        }
        paths.sort_by(|a, b| a.0.cmp(&b.0));
        for (path, entry) in paths {
            if stop() {
                snap.report.truncated = true;
                break;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let git = name == ".git";
            if !git && private(name) {
                snap.report.excluded += 1;
                continue;
            }
            let Ok(m) = entry.metadata() else {
                snap.report.unreadable += 1;
                continue;
            };
            if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                || stack
                    .iter()
                    .rev()
                    .map(|g| g.matched(&path, m.is_dir()))
                    .find(|m| !m.is_none())
                    .is_some_and(|m| m.is_ignore())
            {
                snap.report.excluded += 1;
                continue;
            }
            let modified_ms = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64);
            snap.entries.push(Entry {
                path: path.clone(),
                directory: m.is_dir(),
                git,
                modified_ms,
                bytes: m.len(),
            });
            if git {
                continue;
            }
            if m.is_dir() {
                self.walk(&path, stack, snap, keep, stop, read_text);
                continue;
            }
            if !read_text {
                continue;
            }
            if !m.is_file() || !eligible(&path) || m.len() > FILE_LIMIT {
                snap.report.excluded += 1;
                continue;
            }
            if keep.len() >= DOC_LIMIT
                || snap.report.bytes + m.len() > BYTE_LIMIT
                || snap.report.tokens >= TOKEN_LIMIT
            {
                snap.report.truncated = true;
                continue;
            }
            let Some(bytes) = read(&path, m.len()) else {
                snap.report.unreadable += 1;
                continue;
            };
            snap.report.bytes += bytes.len() as u64;
            let Some(body) = decode(&bytes) else {
                snap.report.excluded += 1;
                continue;
            };
            if self.docs.get(&path).is_none_or(|doc| doc.body != body) {
                if sensitive(&body) {
                    snap.report.excluded += 1;
                    continue;
                }
                let Some(tokens) =
                    crate::token::tokenize_with_limit(&body, TOKEN_LIMIT - snap.report.tokens)
                else {
                    snap.report.truncated = true;
                    continue;
                };
                let count = tokens.len();
                self.docs.insert(
                    path.clone(),
                    Text {
                        body,
                        terms: tokens.into_iter().collect(),
                        count,
                    },
                );
                snap.report.updated += 1;
            }
            let count = self.docs[&path].count;
            if snap.report.tokens + count > TOKEN_LIMIT {
                snap.report.truncated = true;
                continue;
            }
            snap.report.tokens += count;
            keep.insert(path);
        }
        stack.pop();
    }
    pub fn documents(&self) -> usize {
        self.docs.len()
    }
    pub fn search(
        &self,
        query: &str,
        extension: Option<&str>,
        stop: &dyn Fn() -> bool,
    ) -> Vec<Match<'_>> {
        self.find(query, extension, stop, false)
    }

    /// Case-sensitive substring within one line of an authorized document.
    pub fn search_literal(
        &self,
        query: &str,
        extension: Option<&str>,
        stop: &dyn Fn() -> bool,
    ) -> Vec<Match<'_>> {
        if query.trim().is_empty() || query.contains(['\r', '\n']) {
            return Vec::new();
        }
        self.find(query, extension, stop, true)
    }

    fn find(
        &self,
        query: &str,
        extension: Option<&str>,
        stop: &dyn Fn() -> bool,
        literal: bool,
    ) -> Vec<Match<'_>> {
        let terms: BTreeSet<_> = tokenize(query).into_iter().collect();
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for (path, doc) in &self.docs {
            if stop() {
                break;
            }
            if extension.is_some_and(|e| {
                !path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case(e.trim_start_matches('.')))
            }) {
                continue;
            }
            let score = if literal {
                usize::from(doc.body.contains(query))
            } else {
                terms
                    .iter()
                    .filter(|term| doc.terms.contains(*term))
                    .count()
            };
            if score == 0 || !seen.insert(&doc.body) {
                continue;
            }
            for (n, line) in doc.body.lines().enumerate() {
                let position = if literal {
                    line.find(query).map(|i| line[..i].chars().count())
                } else {
                    tokenize(line)
                        .into_iter()
                        .find(|t| terms.contains(t))
                        .map(|word| {
                            let lower = line.to_lowercase();
                            lower.find(&word).map_or(0, |i| lower[..i].chars().count())
                        })
                };
                if let Some(pos) = position {
                    out.push(Match {
                        path,
                        line: n + 1,
                        snippet: line
                            .chars()
                            .skip(pos.saturating_sub(60))
                            .take(220)
                            .collect(),
                        verified: true,
                        score,
                    });
                    break;
                }
            }
        }
        out.sort_by_key(|m| std::cmp::Reverse(m.score));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn literal_queries_require_the_entire_string_on_one_line() {
        let mut catalog = Catalog::default();
        let body = format!("file provider\n{}FileProvider::new()", "索".repeat(100));
        let tokens = tokenize(&body);
        let text = Text {
            body,
            count: tokens.len(),
            terms: tokens.into_iter().collect(),
        };
        catalog.docs.insert(PathBuf::from("example.rs"), text);
        let stop = || false;
        assert_eq!(catalog.search("FileProvider", None, &stop)[0].line, 1);
        let hits = catalog.search_literal("FileProvider::new", Some("rs"), &stop);
        assert_eq!(hits[0].line, 2);
        assert!(hits[0].snippet.contains("FileProvider::new"));
        for q in ["fileProvider", "ProviderX", "provider\n索", ""] {
            assert!(catalog.search_literal(q, None, &stop).is_empty());
        }
        assert!(catalog.search_literal("::", Some("py"), &stop).is_empty());
        assert!(catalog.search_literal("::", None, &|| true).is_empty());
        assert_eq!(catalog.search_literal("::", None, &stop).len(), 1);
    }
    #[test]
    fn scoped_updates_are_verified_and_revocable() {
        let base = std::env::temp_dir().join(format!("aura-catalog-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let root = base.join("src");
        fs::create_dir(&root).unwrap();
        let external = base.join("outside.txt");
        fs::write(&external, "outside").unwrap();
        fs::hard_link(&external, root.join("copy.txt")).unwrap();
        fs::write(root.join(".gitignore"), "omit*\n").unwrap();
        fs::write(root.join("omitted.txt"), "outside").unwrap();
        fs::write(root.join("password.txt"), "outside").unwrap();
        fs::write(root.join("notes.txt"), "password=outside").unwrap();
        fs::write(root.join("long.txt"), vec![b'a'; FILE_LIMIT as usize + 1]).unwrap();
        let text = root.join("mod.rs");
        fs::write(&text, "one\nfn describeIndex() {}").unwrap();
        fs::write(
            root.join("wide.md"),
            "\u{feff}搜索"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let mut idx = Catalog::default();
        let stop = || false;
        assert!(idx.refresh(&[], &stop).roots.is_empty());
        let roots = [root.clone()];
        let first = idx.refresh(&roots, &stop);
        assert_eq!(first.report.updated, 2, "{:?}", first.report);
        assert_eq!(idx.search("搜索", None, &stop).len(), 1);
        assert_eq!(idx.search("index", Some("rs"), &stop)[0].line, 2);
        assert!(idx.search("index", Some("py"), &stop).is_empty());
        assert!(idx.search("outside", None, &stop).is_empty());
        assert!(idx.search_literal("outside", None, &stop).is_empty());
        assert_eq!(idx.refresh(&roots, &stop).report.updated, 0);
        fs::write(&text, "one\nfn describeOther() {}").unwrap();
        assert_eq!(idx.refresh(&roots, &stop).report.updated, 1);
        assert!(idx.search("index", None, &stop).is_empty());
        fs::remove_file(text).unwrap();
        assert_eq!(idx.refresh(&roots, &stop).report.removed, 1);
        assert_eq!(idx.refresh(&[], &stop).report.removed, 1);
        assert_eq!(idx.documents(), 0);
        assert!(safe_root(&root.join("..")).is_none());
        assert!(safe_root(Path::new(r"\\invalid\share")).is_none());
        fs::remove_dir_all(base).unwrap();
    }
}
