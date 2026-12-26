//! Session-scoped, evidence-bearing views. Relations never imply authority to read a path.
use crate::{EntityType, SearchOptions, SearchService};
use lce_content::catalog::{Catalog, Snapshot};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Serialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Relation {
    Contains,
    Repository,
    Toolchain,
    ImageUnderRoot,
    ListensOn,
    Language,
}
#[derive(Debug, Serialize, PartialEq, Clone)]
struct Edge {
    kind: Relation,
    target: String,
    inferred: bool,
    evidence: String,
}
#[derive(Debug, Serialize, PartialEq, Clone)]
struct Entity {
    id: String,
    kind: String,
    name: String,
    path: Option<String>,
    source: String,
    permission: String,
    attributes: Value,
    relations: Vec<Edge>,
}
impl Entity {
    fn new(
        kind: &str,
        key: &str,
        name: &str,
        path: Option<String>,
        source: &str,
        attributes: Value,
    ) -> Self {
        Self {
            id: format!("{kind}:{key}"),
            kind: kind.into(),
            name: name.into(),
            path,
            source: source.into(),
            permission: "metadata_only".into(),
            attributes,
            relations: Vec::new(),
        }
    }
    fn link(&mut self, kind: Relation, target: String, inferred: bool, evidence: &str) {
        self.relations.push(Edge {
            kind,
            target,
            inferred,
            evidence: evidence.into(),
        })
    }
    fn view(&self, at: u64) -> Value {
        let mut value = json!({"id":self.id,"kind":self.kind,"name":self.name,"path":self.path,"attributes":self.attributes,"source":self.source,"observed_ms":at,"permission":self.permission,"relations":self.relations.iter().take(8).collect::<Vec<_>>(),"relation_count":self.relations.len()});
        if self.kind == "process" && self.path.is_none() {
            value["permission"] = json!("unknown")
        }
        value
    }
}
type Graph = BTreeMap<String, Entity>;
fn id_path(path: &Path) -> String {
    path.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_owned()
}
fn basename(path: &Path) -> &str {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
}
fn tool(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "cargo.toml" => Some("cargo"),
        "package.json" => Some("node"),
        "pyproject.toml" | "requirements.txt" => Some("python"),
        "go.mod" => Some("go"),
        "pom.xml" => Some("maven"),
        "build.gradle" => Some("gradle"),
        "cmakelists.txt" => Some("cmake"),
        "global.json" => Some("dotnet"),
        _ => None,
    }
}
fn language(ext: &str) -> Option<&'static str> {
    match ext {
        "rs" => Some("Rust"),
        "js" | "jsx" => Some("JavaScript"),
        "ts" | "tsx" => Some("TypeScript"),
        "cs" => Some("C#"),
        "cpp" | "cc" | "hpp" => Some("C++"),
        "py" => Some("Python"),
        "java" => Some("Java"),
        "go" => Some("Go"),
        "c" | "h" => Some("C"),
        _ => None,
    }
}
fn project(path: &Path, roots: &BTreeMap<PathBuf, String>) -> Option<String> {
    path.ancestors().find_map(|p| roots.get(p).cloned())
}
fn projects(snap: &Snapshot, graph: &mut Graph) -> BTreeMap<PathBuf, String> {
    let mut work = BTreeMap::new();
    for dir in snap.roots.iter().map(PathBuf::as_path).chain(
        snap.entries
            .iter()
            .filter(|e| e.git || tool(basename(&e.path)).is_some())
            .filter_map(|e| e.path.parent()),
    ) {
        let p = id_path(dir);
        let node = Entity::new(
            "workspace",
            &p,
            basename(dir),
            Some(p.clone()),
            "authorized root or project marker",
            json!({"latest_modified_ms":0}),
        );
        work.insert(dir.to_owned(), node.id.clone());
        graph.insert(node.id.clone(), node);
    }
    for e in &snap.entries {
        let Some(owner) = project(&e.path, &work) else {
            continue;
        };
        let p = id_path(&e.path);
        let name = basename(&e.path);
        let ext = e
            .path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let kind = if e.git {
            "git"
        } else if e.directory {
            "directory"
        } else if ext == "log" {
            "log"
        } else if matches!(
            ext.as_str(),
            "exe" | "dll" | "obj" | "pdb" | "rlib" | "jar" | "wasm" | "lib"
        ) {
            "artifact"
        } else if tool(name).is_some()
            || matches!(ext.as_str(), "toml" | "json" | "ini" | "yaml" | "yml")
        {
            "config"
        } else {
            "file"
        };
        let mut item = Entity::new(
            kind,
            &p,
            name,
            Some(p.clone()),
            "directory entry",
            json!({"modified_ms":e.modified_ms,"bytes":e.bytes}),
        );
        if e.git {
            item.name = owner.trim_start_matches("workspace:").to_owned();
        }
        if let Some(workspace) = graph.get_mut(&owner) {
            workspace.link(
                if e.git {
                    Relation::Repository
                } else {
                    Relation::Contains
                },
                item.id.clone(),
                false,
                if e.git {
                    ".git marker"
                } else {
                    "path containment"
                },
            );
            if e.modified_ms
                > workspace.attributes["latest_modified_ms"]
                    .as_u64()
                    .unwrap_or(0)
            {
                workspace.attributes["latest_modified_ms"] = json!(e.modified_ms)
            }
        }
        graph.insert(item.id.clone(), item);
        for (k, v, relation) in [
            ("toolchain", tool(name), Relation::Toolchain),
            ("language", language(&ext), Relation::Language),
        ] {
            if let Some(v) = v {
                let node = Entity::new(
                    k,
                    &format!("{owner}:{v}"),
                    v,
                    Some(p.clone()),
                    "inferred from filename",
                    json!({"installed":null}),
                );
                if !graph.contains_key(&node.id) {
                    if let Some(w) = graph.get_mut(&owner) {
                        w.link(relation, node.id.clone(), true, &p)
                    }
                    graph.insert(node.id.clone(), node);
                }
            }
        }
    }
    for (dir, id) in &work {
        let latest = graph
            .get(id)
            .map(|w| w.attributes["latest_modified_ms"].clone());
        if let Some(repo) = graph.get_mut(&format!("git:{}", id_path(&dir.join(".git")))) {
            repo.attributes["latest_observed_tree_write_ms"] = json!(latest);
            repo.attributes["dirty"] = Value::Null;
        }
    }
    work
}
fn live(graph: &mut Graph, roots: &BTreeMap<PathBuf, String>, warnings: &mut Vec<&'static str>) {
    let mut pids = BTreeMap::new();
    let processes = windows_processes::list_processes_with(windows_processes::ProcessOptions {
        memory: false,
        ..Default::default()
    })
    .unwrap_or_else(|_| {
        warnings.push("processes_unavailable");
        vec![]
    });
    for p in processes {
        let owner = p
            .exe_path
            .as_ref()
            .and_then(|path| project(Path::new(&format!(r"\\?\{path}")), roots));
        let build = matches!(
            p.name.to_ascii_lowercase().as_str(),
            "rustc.exe"
                | "cargo.exe"
                | "cl.exe"
                | "msbuild.exe"
                | "cmake.exe"
                | "gcc.exe"
                | "clang.exe"
                | "javac.exe"
                | "ninja.exe"
        );
        let proc = Entity::new(
            "process",
            &format!(
                "{}:{}",
                p.pid,
                p.start_time
                    .map_or_else(|| "unknown".into(), |t| t.to_string())
            ),
            &p.name,
            p.exe_path,
            "Toolhelp32",
            json!({"pid":p.pid,"start_ms":p.start_time,"build_candidate":build,"workspace":owner}),
        );
        if let Some(w) = owner.and_then(|id| graph.get_mut(&id)) {
            w.link(
                Relation::ImageUnderRoot,
                proc.id.clone(),
                true,
                "image path under workspace",
            )
        }
        pids.insert(p.pid, proc.id.clone());
        graph.insert(proc.id.clone(), proc);
    }
    let (ports, degraded) = crate::ports::listeners();
    if degraded {
        warnings.push("tcp_partial")
    }
    for (addr, port, pid) in ports {
        let listener = Entity::new(
            "port",
            &format!("tcp:{addr}:{port}:{pid}"),
            &port.to_string(),
            None,
            "GetExtendedTcpTable",
            json!({"address":addr,"port":port,"pid":pid,"transport":"tcp"}),
        );
        if let Some(proc) = pids.get(&pid).and_then(|id| graph.get_mut(id)) {
            proc.link(
                Relation::ListensOn,
                listener.id.clone(),
                false,
                "TCP owner PID",
            )
        }
        graph.insert(listener.id.clone(), listener);
    }
}

#[derive(Default, Debug)]
pub struct Context {
    catalog: Catalog,
    history: VecDeque<(u64, Graph, bool)>,
    native: Graph,
    native_at: u64,
}
type Reply = Result<Value, &'static str>;
fn page(items: impl IntoIterator<Item = Value>, args: &Value, at: u64) -> Reply {
    let offset = args["offset"].as_u64().unwrap_or_default() as usize;
    let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 100) as usize;
    let mut budget = args["budget_tokens"]
        .as_u64()
        .unwrap_or(16384)
        .clamp(1024, 65536) as usize;
    let mut results = Vec::new();
    let mut next = None;
    for item in items.into_iter().skip(offset) {
        // UTF-8 byte length conservatively charges at most one token per byte for byte BPE.
        let cost = item.to_string().len() + 1;
        if cost > budget || results.len() == limit {
            if results.is_empty() {
                return Err("budget-too-small");
            }
            next = Some(offset + results.len());
            break;
        }
        budget -= cost;
        results.push(item);
    }
    Ok(json!({"results":results,"next_offset":next,"observed_ms":at,"untrusted":true}))
}
impl Context {
    pub fn query(
        &mut self,
        service: &SearchService,
        method: &str,
        args: &Value,
        cancel: &dyn Fn() -> bool,
    ) -> Reply {
        let start = Instant::now();
        let stop = || cancel() || start.elapsed() >= Duration::from_secs(8);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let at = self.history.back().map_or(now, |(n, _, _)| now.max(n + 1));
        let scope = service.settings().content_roots;
        let snap = if method == "search_content" {
            self.catalog.refresh(&scope, &stop)
        } else {
            Catalog::metadata(&scope, &stop)
        };
        if stop() {
            return Err("timeout");
        }
        let query = args["query"].as_str().unwrap_or("");
        let kind = args["kind"].as_str().unwrap_or("");
        let mut warnings = vec![];
        let mut reply = if method == "search_content" {
            if query.trim().is_empty() {
                return Err("invalid-query");
            }
            let extension = args["extension"].as_str();
            let hits = match args["mode"].as_str().unwrap_or("terms") {
                "terms" => self.catalog.search(query, extension, &stop),
                "literal" if !query.contains(['\r', '\n']) => {
                    self.catalog.search_literal(query, extension, &stop)
                }
                _ => return Err("invalid-query"),
            };
            page(
                hits.into_iter().map(|hit| {
                    let mut v = json!(hit);
                    v["source"] = json!("authorized document");
                    v["path"] = json!(id_path(hit.path));
                    v
                }),
                args,
                at,
            )?
        } else {
            let mut graph = Graph::new();
            let roots = projects(&snap, &mut graph);
            let id = args["id"].as_str().unwrap_or("");
            // Project-only views avoid inspecting unrelated Windows processes.
            // A delta compares the same domains as its starting observation.
            let include_runtime = match method {
                "search" => matches!(kind, "" | "process" | "port"),
                "get_related_entities" | "get_project_context" => {
                    id.starts_with("process:")
                        || id.starts_with("port:")
                        || matches!(kind, "" | "process" | "port")
                }
                "get_entity" => {
                    id.starts_with("workspace:")
                        || id.starts_with("process:")
                        || id.starts_with("port:")
                }
                "get_changes_since" => self
                    .history
                    .iter()
                    .find(|(stamp, _, _)| Some(*stamp) == args["since"].as_u64())
                    .is_some_and(|(_, _, runtime)| *runtime),
                _ => false,
            };
            if include_runtime {
                live(&mut graph, &roots, &mut warnings);
            }

            let response = match method {
                "get_changes_since" => {
                    let since = args["since"].as_u64().ok_or("invalid-cursor")?;
                    let old = &self
                        .history
                        .iter()
                        .find(|(cursor, _, _)| *cursor == since)
                        .ok_or("expired-cursor")?
                        .1;
                    let changed=graph.iter().filter(|(k,e)|old.get(*k)!=Some(*e)).map(|(k,e)|json!({"change":if old.contains_key(k){"updated"}else{"observed"},"entity":e.view(at)}));
                    let missing = old
                        .keys()
                        .filter(|k| !graph.contains_key(*k))
                        .map(|k| json!({"change":"no_longer_observed","id":k}));
                    page(changed.chain(missing), args, at)?
                }
                "get_entity" | "get_project_context" | "get_related_entities" => {
                    let node = graph
                        .get(id)
                        .or_else(|| self.native.get(id))
                        .ok_or("unknown-entity")?;
                    let observed = if id.starts_with("native:") {
                        self.native_at
                    } else {
                        at
                    };
                    if method == "get_project_context" && node.kind != "workspace" {
                        return Err("not-workspace");
                    }
                    if method == "get_entity" {
                        json!({"entity":node.view(observed),"observed_ms":at,"untrusted":true})
                    } else {
                        let outgoing = node.relations.iter().filter_map(|edge| {
                            graph.get(&edge.target).map(|target| (edge, target))
                        });
                        let incoming = graph.values().flat_map(|n| {
                            n.relations
                                .iter()
                                .filter(|edge| edge.target == id)
                                .map(move |edge| (edge, n))
                        });
                        let mut list = outgoing
                            .chain(incoming)
                            .filter(|(_, e)| kind.is_empty() || e.kind == kind)
                            .collect::<Vec<_>>();
                        list.sort_by_key(|(_, e)| match e.kind.as_str() {
                            "git" | "toolchain" | "process" | "language" => 0,
                            "log" | "config" | "artifact" => 1,
                            _ => 2,
                        });
                        let mut r = page(
                            list.into_iter()
                                .map(|(edge, e)| json!({"edge":edge,"entity":e.view(at)})),
                            args,
                            at,
                        )?;
                        r["entity"] = node.view(observed);
                        r
                    }
                }
                "search" => {
                    let mut matches = Vec::new();
                    let lower = query.to_lowercase();
                    let native = EntityType::parse(kind);
                    if (kind.is_empty() && !query.is_empty())
                        || native.is_some_and(|t| t != EntityType::Process)
                    {
                        let outcome = service.search(
                            query,
                            &SearchOptions {
                                types: native.into_iter().collect(),
                                limit: Some(500),
                                explain: false,
                            },
                        );
                        if outcome.truncated {
                            warnings.push("native_truncated")
                        }
                        if !outcome.warnings.is_empty() {
                            warnings.push("provider_warning")
                        }
                        self.native.clear();
                        self.native_at = at;
                        for r in outcome.results {
                            if r.entity_type == EntityType::Process {
                                continue;
                            }
                            let mut n = Entity::new(
                                r.entity_type.as_str(),
                                &r.id,
                                &r.display_name,
                                r.path,
                                "SearchService snapshot",
                                json!(r.metadata),
                            );
                            n.id = format!("native:{}", r.id);
                            matches.push(n.view(at));
                            self.native.insert(n.id.clone(), n);
                        }
                    }
                    let mut found = graph
                        .values()
                        .filter(|e| {
                            (kind.is_empty() || e.kind == kind)
                                && (e.name.to_lowercase().contains(&lower)
                                    || e.path
                                        .as_ref()
                                        .is_some_and(|p| p.to_lowercase().contains(&lower))
                                    || (lower == "build"
                                        && e.attributes["build_candidate"] == true))
                        })
                        .collect::<Vec<_>>();
                    found.sort_by_key(|e| {
                        (
                            e.name.to_lowercase() != lower,
                            std::cmp::Reverse(
                                e.attributes["latest_observed_tree_write_ms"]
                                    .as_u64()
                                    .or_else(|| e.attributes["latest_modified_ms"].as_u64())
                                    .unwrap_or(0),
                            ),
                        )
                    });
                    page(
                        found.into_iter().map(|e| e.view(at)).chain(matches),
                        args,
                        at,
                    )?
                }
                _ => return Err("unknown-method"),
            };
            if stop() {
                return Err("timeout");
            }
            self.history.push_back((at, graph, include_runtime));
            while self.history.len() > 4 {
                self.history.pop_front();
            }
            response
        };
        if stop() {
            return Err("timeout");
        }
        reply["coverage"] = json!(snap.report);
        if method != "search_content" {
            reply["coverage"]["runtime"] =
                json!(self.history.back().is_some_and(|(_, _, runtime)| *runtime));
        }
        reply["warnings"] = json!(warnings);
        reply["documents"] = json!(self.catalog.documents());
        reply["elapsed_ms"] = json!(start.elapsed().as_millis());
        Ok(reply)
    }
}

#[cfg(feature = "project-journal")]
pub mod journal;
