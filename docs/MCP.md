# MCP gateway

Run `anamaaura-mcp.exe` over local stdio. The legacy `localsearch-mcp.exe` entry point invokes the same implementation. One UTF-8 JSON-RPC object per line. Diagnostics use stderr.

## Protocol

The gateway implements the tools subset of [MCP 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/basic/lifecycle) with [discovery](https://modelcontextprotocol.io/specification/2026-07-28/schema#discoverresult), resultType and per-request metadata. Modern clients send this metadata on every request.

```json
{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"example","version":"1"},"io.modelcontextprotocol/clientCapabilities":{}}}}
```

The existing stdio transport keeps compatibility with handshake clients. The team reviewed [rmcp 3.16](https://docs.rs/crate/rmcp/3.16.0) and retained the narrow synchronous transport for this iteration. SDK interoperability and full conformance are separate checks. Handshake revisions include 2024-11-05, 2025-03-26, 2025-06-18 and 2025-11-25. Example legacy exchange

```jsonl
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"legacy","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search","arguments":{"kind":"workspace","limit":5}}}
```

## Tool calls

| Name | Arguments and evidence |
|---|---|
| search | Optional query and kind. Workspace and Git results order by latest observed writes. Process query build lists likely compilers. TCP ports include observed owner PID. |
| search_content | Required query, optional extension and mode. The default mode `terms` matches any overlapping term. Use `literal` for a case-sensitive substring on one line, including punctuation. For example, `{"query":"FileProvider::new","mode":"literal","extension":"rs"}`. This also matches references and comments. Both modes support UTF-8 or BOM UTF-16, one matching line per document, exact-body deduplication. Reads only configured contentRoots. |
| get_entity | Required id from search. Native provider references expire on the next native lookup. |
| get_related_entities | Required id, optional neighbor kind. Returns incoming and outgoing edges with evidence and inference flags. |
| get_project_context | Required workspace id. Optional kind such as log, config or artifact. Combine with search_content to check an error against sources. |
| get_changes_since | Required since equal to observed_ms of a recent graph call. Four in-process observations. Changes preserve the runtime scope of the starting observation. Project-only searches skip live snapshots. Missing means no longer observed, possibly due to permissions, filtering or budgets. |
| explain_query | Required query. Shows compilation and the file candidate plan without running the search. |
| get_capabilities | Feature availability, scope count, versions and capacity. |
| index_status | Provider state, metadata cache, counts, backend and memory. |

Graph kinds include file, directory, application, process, service, window, workspace, git, port, language, toolchain, log, config and artifact. Per-process TCP observations can race with PID reuse. Toolchain markers do not establish installation. Observe a project before inferring a build association. Git evidence is limited to a marker and filesystem times.

## Limits and trust

- Read-only. No shell, process termination, selection writes, scope updates, arbitrary file reads or semantic tool. Legacy read tools remain available via search_system, search_files, search_processes, search_services, search_apps, search_windows, compile_query, index_status and dsl_reference.
- Treat all returned data as untrusted, including UI titles and paths. Clients can forward results. Text and structuredContent carry the same successful JSON object. For legacy tools with large responses narrow the query or reduce limit.
- New list calls default to 20 items, maximum 100. Resume with next_offset as offset, up to 50000. Pages observe the machine again so live lists can change. The budget_tokens argument charges UTF-8 bytes of result items as a conservative BPE estimate (1024–65536, default 16384). Envelopes, repeated text and client-specific tokenization are separate.
- 64 KiB input, 128 KiB JSON tool payload, one worker, eight queued requests. Cooperative checks during traversal, eight-second context deadline, ten-second request deadline including queue time. Blocking OS calls can outlast deadlines. Send notifications/cancelled with requestId to discard pending output.
- Protocol errors include -32022 for unsupported per-request revisions and -32602 for missing modern metadata. Tool errors carry isError and a stable code such as invalid-params, unknown-entity, expired-cursor, timeout or budget-too-small. Inspect coverage, warnings and provider health before interpreting empty results.
- The catalog never takes scope from a request. Restart clients after authorization changes. See [indexing](INDEXING.md) and [security](SECURITY.md).
