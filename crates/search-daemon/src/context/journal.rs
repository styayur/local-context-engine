//! Experimental host-owned project history. A client cannot select a database,
//! grant or path. This module is excluded from default builds.
use super::{projects, Catalog, Graph};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use std::path::Path;

const RETAIN: i64 = 4096;
const SCHEMA: u32 = 1;
const APPLICATION: u32 = 0x41555241;

#[derive(Debug)]
pub enum Error {
    Storage(rusqlite::Error),
    InvalidDatabase,
    InvalidCursor,
    LostEvents,
    Incomplete,
    Limit,
}
impl From<rusqlite::Error> for Error {
    fn from(value: rusqlite::Error) -> Self {
        Self::Storage(value)
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Cursor {
    pub stream: String,
    pub sequence: i64,
}

#[derive(Debug, Serialize)]
pub struct Change {
    pub cursor: Cursor,
    pub observed_ms: i64,
    pub change: String,
    pub id: String,
}

#[derive(Debug, Serialize)]
pub struct Observation {
    pub cursor: Cursor,
    pub observed_ms: i64,
    pub changes: Vec<Change>,
    pub more: bool,
    pub entities: usize,
}

#[derive(Debug)]
pub struct ProjectJournal {
    db: Connection,
}

impl ProjectJournal {
    /// The host supplies a private, dedicated database. Do not accept MCP input.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let mut db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_millis(500))?;
        db.execute_batch(
            "PRAGMA trusted_schema=OFF; PRAGMA secure_delete=ON;
            PRAGMA synchronous=FULL; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-2048;
            PRAGMA max_page_count=16384;",
        )?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let app: u32 = tx.query_row("PRAGMA application_id", [], |row| row.get(0))?;
        let version: u32 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if (app, version) == (0, 0)
            && tx.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
                r.get::<_, i64>(0)
            })? == 0
        {
            tx.execute_batch("CREATE TABLE scope(singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                roots TEXT NOT NULL, stream TEXT NOT NULL, seq INTEGER NOT NULL, seen INTEGER NOT NULL);
                CREATE TABLE nodes(id TEXT PRIMARY KEY, body TEXT NOT NULL) WITHOUT ROWID;
                CREATE TABLE events(seq INTEGER PRIMARY KEY, seen INTEGER NOT NULL,
                kind TEXT NOT NULL, id TEXT NOT NULL);")?;
            tx.pragma_update(None, "application_id", APPLICATION)?;
            tx.pragma_update(None, "user_version", SCHEMA)?;
        } else if (app, version) != (APPLICATION, SCHEMA) {
            return Err(Error::InvalidDatabase);
        }
        tx.commit()?;
        Ok(Self { db })
    }

    /// Refresh using only the host's validated settings. Replacing the grant
    /// invalidates all earlier cursors, including on an interrupted first scan.
    pub fn observe(
        &mut self,
        settings: &crate::Settings,
        since: Option<&Cursor>,
        limit: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<Observation, Error> {
        let snapshot = Catalog::metadata(&settings.content_roots, stop);
        let roots = serde_json::to_string(&snapshot.roots).map_err(|_| Error::Limit)?;
        let mut graph = Graph::new();
        projects(&snapshot, &mut graph);
        let complete = !snapshot.report.truncated && snapshot.report.unreadable == 0 && !stop();
        self.commit(&roots, &graph, complete, since, limit)
    }

    /// Resolve a project ID using the current grant and the latest complete
    /// observation. A concurrent writer invalidates the read instead of
    /// allowing a different grant to supply the body.
    pub fn resolve(
        &mut self,
        settings: &crate::Settings,
        id: &str,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<serde_json::Value>, Error> {
        let observed = self.observe(settings, None, 1, stop)?;
        let body: Option<String> = self
            .db
            .query_row(
                "SELECT body FROM nodes,scope WHERE id=?1 AND stream=?2 AND seq=?3 AND seen=?4",
                params![
                    id,
                    observed.cursor.stream,
                    observed.cursor.sequence,
                    observed.observed_ms
                ],
                |r| r.get(0),
            )
            .optional()?;
        body.map(|s| {
            let mut value: serde_json::Value =
                serde_json::from_str(&s).map_err(|_| Error::InvalidDatabase)?;
            let obj = value.as_object_mut().ok_or(Error::InvalidDatabase)?;
            obj.insert("observed_ms".to_owned(), observed.observed_ms.into());
            obj.insert("untrusted".to_owned(), true.into());
            Ok(value)
        })
        .transpose()
    }

    /// Erase the entire retained grant. No attempt to infer deletion from a
    /// missing path or a partial traversal.
    pub fn revoke(&mut self) -> Result<(), Error> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("DELETE FROM events; DELETE FROM nodes; DELETE FROM scope;")?;
        tx.commit()?;
        Ok(())
    }

    fn commit(
        &mut self,
        roots: &str,
        graph: &Graph,
        complete: bool,
        since: Option<&Cursor>,
        limit: usize,
    ) -> Result<Observation, Error> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let prior: Option<String> = tx
            .query_row("SELECT roots FROM scope", [], |r| r.get(0))
            .optional()?;
        if prior.as_deref() != Some(roots) {
            tx.execute_batch("DELETE FROM events; DELETE FROM nodes; DELETE FROM scope;")?;
            tx.execute(
                "INSERT INTO scope VALUES(1,?1,lower(hex(randomblob(16))),0,0)",
                [roots],
            )?;
        }
        if !complete {
            tx.commit()?;
            return Err(Error::Incomplete);
        }
        let (stream, mut seq): (String, i64) =
            tx.query_row("SELECT stream, seq FROM scope", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let now = search_core::clock::now_ms();
        let mut old = std::collections::BTreeMap::new();
        {
            let mut stmt = tx.prepare("SELECT id,body FROM nodes ORDER BY id")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                old.insert(row.get::<_, String>(0)?, row.get::<_, String>(1)?);
            }
        }
        let mut bytes = 0;
        for (id, node) in graph {
            let body = serde_json::to_string(node).map_err(|_| Error::Limit)?;
            bytes += body.len();
            if bytes > 16 * 1024 * 1024 {
                return Err(Error::Limit);
            }
            let prev = old.remove(id);
            if prev.as_ref() == Some(&body) {
                continue;
            }
            let kind = if prev.is_some() {
                "updated"
            } else {
                "observed"
            };
            tx.execute(
                "INSERT OR REPLACE INTO nodes VALUES(?1,?2)",
                params![id, body],
            )?;
            seq = seq.checked_add(1).ok_or(Error::Limit)?;
            tx.execute(
                "INSERT INTO events VALUES(?1,?2,?3,?4)",
                params![seq, now, kind, id],
            )?;
        }
        for id in old.keys() {
            tx.execute("DELETE FROM nodes WHERE id=?1", [id])?;
            seq = seq.checked_add(1).ok_or(Error::Limit)?;
            tx.execute(
                "INSERT INTO events VALUES(?1,?2,'no_longer_observed',?3)",
                params![seq, now, id],
            )?;
        }
        let floor = seq.saturating_sub(RETAIN).max(0);
        tx.execute("DELETE FROM events WHERE seq<=?1", [floor])?;
        tx.execute("UPDATE scope SET seq=?1,seen=?2", params![seq, now])?;
        let mut cursor = Cursor {
            stream,
            sequence: seq,
        };
        let mut changes = Vec::new();
        if let Some(from) = since {
            if from.stream != cursor.stream || from.sequence < 0 || from.sequence > seq {
                tx.commit()?;
                return Err(Error::InvalidCursor);
            }
            if from.sequence < floor {
                tx.commit()?;
                return Err(Error::LostEvents);
            }
            let mut stmt = tx.prepare(
                "SELECT seq,seen,kind,id FROM events WHERE seq>?1 ORDER BY seq LIMIT ?2",
            )?;
            let mut rows = stmt.query(params![from.sequence, limit.clamp(1, 100) as i64])?;
            while let Some(row) = rows.next()? {
                cursor.sequence = row.get(0)?;
                changes.push(Change {
                    cursor: cursor.clone(),
                    observed_ms: row.get(1)?,
                    change: row.get(2)?,
                    id: row.get(3)?,
                });
            }
        }
        tx.commit()?;
        Ok(Observation {
            observed_ms: now,
            more: cursor.sequence < seq,
            cursor,
            changes,
            entities: graph.len(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::Entity;
    use serde_json::json;

    #[test]
    fn real_project_resolution_records_edges_and_revokes_without_stale_reads() {
        let dir = std::env::temp_dir().join(format!(
            "aura-project-{}-{}",
            std::process::id(),
            search_core::clock::now_ms()
        ));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]").unwrap();
        let mut settings = crate::Settings {
            content_roots: vec![dir.clone()],
            ..Default::default()
        };
        let mut store = ProjectJournal::open(Path::new(":memory:")).unwrap();
        let id = format!(
            "workspace:{}",
            super::super::id_path(&dir.canonicalize().unwrap())
        );
        let first = store.observe(&settings, None, 10, &|| false).unwrap();
        let entity = store.resolve(&settings, &id, &|| false).unwrap().unwrap();
        let links = entity["relations"].as_array().unwrap();
        assert!(links
            .iter()
            .any(|v| v["kind"] == "toolchain" && v["inferred"] == true));
        assert!(links
            .iter()
            .any(|v| v["kind"] == "contains" && v["inferred"] == false));
        std::fs::write(dir.join("工程.log"), "synthetic").unwrap();
        let delta = store
            .observe(&settings, Some(&first.cursor), 10, &|| false)
            .unwrap();
        assert!(delta.changes.iter().any(|v| v.id.ends_with("工程.log")));
        settings.content_roots.clear();
        assert!(store.resolve(&settings, &id, &|| false).unwrap().is_none());
        assert!(matches!(
            store.observe(&settings, Some(&delta.cursor), 10, &|| false),
            Err(Error::InvalidCursor)
        ));
        std::fs::remove_file(dir.join("工程.log")).unwrap();
        std::fs::remove_file(dir.join("Cargo.toml")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    fn graph(ids: &[&str]) -> Graph {
        ids.iter()
            .map(|key| {
                let node = Entity::new("file", key, key, None, "fixture", json!({}));
                (node.id.clone(), node)
            })
            .collect()
    }

    #[test]
    fn reopening_coalesces_unchanged_nodes_and_replays_in_order() {
        let path = std::env::temp_dir().join(format!(
            "aura-journal-{}-{}.db",
            std::process::id(),
            search_core::clock::now_ms()
        ));
        let first = ProjectJournal::open(&path)
            .unwrap()
            .commit("a", &graph(&["x"]), true, None, 1)
            .unwrap();
        {
            let mut store = ProjectJournal::open(&path).unwrap();
            let same = store
                .commit("a", &graph(&["x"]), true, Some(&first.cursor), 1)
                .unwrap();
            assert!(same.changes.is_empty());
            let next = store
                .commit("a", &graph(&["y"]), true, Some(&same.cursor), 1)
                .unwrap();
            assert!(next.more);
            assert_eq!(next.changes[0].change, "observed");
            let last = store
                .commit("a", &graph(&["y"]), true, Some(&next.cursor), 1)
                .unwrap();
            assert_eq!(last.changes[0].change, "no_longer_observed");
            assert_eq!(last.changes[0].id, "file:x");
            assert!(!last.more);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn partial_scans_retain_state_and_scope_changes_invalidate_cursors() {
        let mut store = ProjectJournal::open(Path::new(":memory:")).unwrap();
        let first = store.commit("a", &graph(&["x"]), true, None, 10).unwrap();
        assert!(matches!(
            store.commit("a", &Graph::new(), false, None, 10),
            Err(Error::Incomplete)
        ));
        let same = store
            .commit("a", &graph(&["x"]), true, Some(&first.cursor), 10)
            .unwrap();
        assert!(same.changes.is_empty());
        assert!(matches!(
            store.commit("b", &Graph::new(), false, None, 10),
            Err(Error::Incomplete)
        ));
        assert!(matches!(
            store.commit("b", &Graph::new(), true, Some(&same.cursor), 10),
            Err(Error::InvalidCursor)
        ));
        store.revoke().unwrap();
        for table in ["scope", "nodes", "events"] {
            assert_eq!(
                store
                    .db
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
    }

    #[test]
    fn retention_loss_and_failed_transactions_are_explicit() {
        let mut store = ProjectJournal::open(Path::new(":memory:")).unwrap();
        let first = store.commit("a", &graph(&["x"]), true, None, 10).unwrap();
        store
            .db
            .execute_batch(
                "CREATE TEMP TRIGGER interrupt BEFORE INSERT ON events
            BEGIN SELECT RAISE(ABORT,'injected'); END;",
            )
            .unwrap();
        assert!(matches!(
            store.commit("a", &graph(&["z"]), true, None, 10),
            Err(Error::Storage(_))
        ));
        store.db.execute_batch("DROP TRIGGER interrupt;").unwrap();
        let same = store
            .commit("a", &graph(&["x"]), true, Some(&first.cursor), 10)
            .unwrap();
        assert!(same.changes.is_empty());
        let mut many = Graph::new();
        for i in 0..=RETAIN {
            many.extend(graph(&[&i.to_string()]));
        }
        assert!(matches!(
            store.commit("a", &many, true, Some(&first.cursor), 10),
            Err(Error::LostEvents)
        ));
        assert_eq!(
            store
                .db
                .query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            RETAIN
        );
    }
}
