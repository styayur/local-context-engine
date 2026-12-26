# Architecture

AnamaAura separates query meaning, operating-system access, candidate planning and
ranking. The same SearchService composes these parts for CLI, Desktop and MCP.

## Data flow

```text
Input → query-dsl → SearchQuery → SearchService / Search Core
                                    ├─ file provider → planner → accelerators
                                    │                    ↓          ↓
                                    │              authoritative candidate verification
                                    └─ app / process / service / window snapshots
                                                       ↓
                                      ranking → stable tie-breaking → results
```

A candidate index is a conservative filter, not the definition of a match.
Unindexable conjuncts remain in verification. The same query, snapshot, settings
and usage state produce the same ordered results; live state and relative time
are explicit inputs. Result and candidate budgets bound work, so a capped result
is not a claim that every matching record was returned.

## Responsibilities

| Module | Owns |
|---|---|
| `search-core` | Entity, query, result, matcher and provider/ranker interfaces |
| `query-dsl` | Explicit DSL and rule-based English/Chinese compilation |
| `ranking` | Named score components and local usage weighting |
| `windows-files` | Store, planner, accelerators, scan/MFT/USN, persistence |
| Other `windows-*` providers | Domain-specific Windows snapshots |
| `search-daemon` | Composition, settings and user actions; not a required background daemon |
| `index-protocol`, `index-client`, `index-service` | Optional privileged process boundary |
| CLI, MCP and Desktop | Presentation and transport |

See [Query Engine](QUERY_ENGINE.md), [Indexing](INDEXING.md) and
[Providers](PROVIDERS.md) for the implemented interfaces and constraints.

## Reliability boundaries

Per-volume identity and journal cursors prevent one volume's failure from
invalidating another. Store and accelerators mutate together under a write lock;
journal I/O and parsing occur outside that critical section. Persisted state is
versioned, and unsupported caches are rebuilt. Health/degraded states are visible
to callers rather than being represented as proof of freshness.

The optional index service answers typed requests over a local named pipe.
Search is read-only; activation and confirmed process termination remain in the
user process. [Security](SECURITY.md) documents what that boundary does and does
not protect.

## Machine context layers

| Layer | Implementation |
|---|---|
| 1 Native providers | Existing Windows providers plus GetExtendedTcpTable for IPv4 and IPv6 listeners |
| 2 Machine entities | LocalEntity and typed graph entities with evidence, attributes and observation times |
| 3 Storage | Versioned file metadata, bounded in-memory text catalog and four process-local graph observations |
| 4 Retrieval | Existing planner and ranker, term overlap and exact text deduplication |
| 5 Orchestration | search-daemon context, typed incoming and outgoing edges, scoped changes and item budgets |
| 6 Gateway | Read-only local stdio tools with schema validation and legacy negotiation |

Workspace recognition uses authorized roots and manifests. Git markers, observed writes and
TCP ownership are separate facts. Toolchain and language links are inferences.
Executable containment is a weak association, and missing evidence stays unknown.
Only drive metadata persists across sessions. Restarting expires text and graph observations.

## Cognition research branch · opt-in project journal

The project-journal feature in search-daemon exposes a host-only ProjectJournal.
Default builds and MCP still have the four-observation in-memory behavior above.
Use a separate administrator- or user-controlled private directory for tests.
The database contains sensitive identifiers, paths and relation evidence.
Do not pass a database path or root list from a remote client.

The current MessagePack metadata snapshot is compact for bulk reload, but it
would rewrite every retained event on a small update. SQLite gives a single
transaction for the node changes and cursor advance, local crash rollback
and indexed sequence reads without a second server. An embedded graph server
would duplicate the existing typed relation model. This prototype stores
project nodes and their outgoing evidence as JSON, with an observation time
for the whole snapshot. It compares a bounded traversal against retained
nodes, writes only differences and retains the latest 4,096 changes. It
does not retain text bodies. A new scope starts a new cursor stream. A missing
node after a complete scan becomes no_longer_observed. An incomplete scan
cannot certify removal. A cursor outside retention requires a new snapshot.
Explicit revoke clears all three tables. Logical removal does not guarantee
physical disk erasure or cleanup of backups.

The caller must supply current settings and invoke revoke when authorization
is withdrawn. No watcher, automatic grant notification, runtime process
history, rename-stable file ID, multiwriter ordering guarantee or production
storage location is selected yet. Test with a single writer. Schema 1 initializes
only an empty database and rejects unknown versions. Migration from a previous
durable project graph is untested. The optional rusqlite 0.44 dependency needs
Rust 1.89 or later. The default feature set does not link it.

~~~powershell
cargo test --locked -p search-daemon --features project-journal
cargo clippy --locked -p search-daemon --all-targets --all-features -- -D warnings
~~~
