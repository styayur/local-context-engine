# Indexing

## Stored data

The file store keeps names and metadata and reconstructs full paths from parent
relationships. Accelerators retain extension postings, prefix keys and selected
full-path trigrams. File contents, embeddings and a vector database are not part
of this index. Settings and optional bounded usage data are also stored locally;
protect the cache as sensitive metadata. See [Security](SECURITY.md).

## Backends

In v0.3 the default drive scope is empty. Set indexedDrives in Desktop → Index or in
`%LOCALAPPDATA%\LocalContextEngine\settings.json` to allow fixed drive letters.
Restart and rebuild with the desired backend. A path filter never grants access or restricts collection.
Maximum default metadata entries are 1,000,000. Service scope belongs to its own account.

The separate contentRoots array authorizes folder metadata and text. It has no drive fallback.
The session catalog scans at most 16 roots, 24 directory levels and 8,192 entries, retaining
at most 4,096 documents, 16 MiB of inputs and 500,000 tokens. Each document must fit
512 KiB. Text queries recheck authorized bytes and update only changed token sets.
Coverage reports skips, unreadable inputs, changes and truncation. Metadata scans read
ignore rules without indexing the bodies. No production text index is serialized to disk.

| Backend | Behavior | Limitations |
|---|---|---|
| Directory scan | Walk readable directories under the current account | Filesystem I/O cost; inaccessible paths omitted; links/junctions not followed |
| NTFS MFT/USN | Enumerate names and replay journal mutations | Elevated volume access; NTFS-specific; raw metadata may expose names beyond normal directory ACL visibility |
| Optional index service | Own privileged volume handles and per-volume workers | Experimental deployment boundary; not installed by a normal CLI build |

`auto`, `scan` and `mft-usn` are backend choices. Availability and privilege
influence selection; inspect `--index-status` rather than assuming MFT was used.
MFT file-size metadata is limited; a size-dependent query is not equivalent to
reading file contents or stat-ing every file.

## Journal consistency

Volume identity uses a volume GUID with serial/mount metadata, not only a drive
letter. Each volume has its own journal ID, window and cursor. A missing cursor,
recreated journal or out-of-window cursor requires a rebuild. Offline or denied
volumes are reported separately. Workers use bounded journal reads and backoff;
mutation batches update the store and accelerators together. `Changes` reports
volume journal advances, not a complete per-file event API.

The cache uses versioned MessagePack with named fields (current schema 3).
On startup the provider checks each drive letter, volume identity, serial and
filesystem against the mounted scope. Rebuild older caches that only recorded
letters. This check does not monitor hot swaps during a running session.
Incompatible state is rebuilt rather than guessed at. A stale/degraded state is
visible health information, not a guarantee of current results.

## Resource use

Common trigram postings are pruned during construction; dropped-trigram state
survives updates and persistence. Prefix capacity is compacted, and path caching
retains directory strings. These reduce transient allocations without a new
compressed posting format. Retained index estimates and process working set
measure different things; [Benchmarks](BENCHMARKS.md) reports both.

```powershell
anamaaura --index-status
anamaaura --rebuild-index
anamaaura --update-index
anamaaura --service-status
```

Rebuild/update modify local index state, not source files. Follow the
[service security boundary](SECURITY.md#mft-and-permissions) before installing
an elevated service.
