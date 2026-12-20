# AnamaAura

**Perceive the machine.** A local-first machine context engine for AI agents.

[简体中文](README.zh-CN.md) · [Guide](docs/README.md) · [Windows downloads](https://github.com/styayur/AnamaAura/releases/latest) · [Project site](https://styayur.github.io/AnamaAura/)

**v0.3.0 Anamorphosis is in development.** The published [v0.2.0 Windows packages](https://github.com/styayur/AnamaAura/releases/tag/v0.2.0) use the Local Context Engine name. Verify their SHA256SUMS.txt before running. In that older release an empty drive list scans all fixed drives. Review the scope before using it.

## Build on Windows x64

Install current stable Rust MSVC and Visual Studio C++ Build Tools. From PowerShell run

```powershell
git clone https://github.com/styayur/AnamaAura
cd AnamaAura
cargo build --release --locked
.\target\release\anamaaura.exe --index-status
.\target\release\anamaaura.exe --json "type:process cargo"
```

The CLI supports the [DSL](docs/DSL.md), English and Chinese rule-based queries, and legacy `localsearch.exe` syntax. Exit codes are 0 for hits, 1 for no matches and 2 for failure. For the desktop use Node 22, npm and WebView2. Run `npm ci --prefix apps/desktop` and `npm run tauri:dev --prefix apps/desktop`.

## Give access deliberately

Both file scopes start empty in v0.3. Close clients, back up existing settings and edit only the relevant fields in `%LOCALAPPDATA%\LocalContextEngine\settings.json` (UTF-8). You can also use Desktop → Settings → Index. For example

```json
{"indexedDrives":[],"contentRoots":["D:\\Projects\\example"],"indexBackend":"scan"}
```

- `contentRoots` authorizes project metadata **and matching text snippets**. Use dedicated working folders safe to share with your MCP client. No shell or model runs. Read [privacy limits](docs/SECURITY.md).
- `indexedDrives` enables traditional drive-wide name and path indexing. Use explicit drive letters, restart and run `anamaaura --backend scan --rebuild-index`. Path filters only restrict results. Elevated [MFT/USN](docs/INDEXING.md) can reveal otherwise hidden names.
- Legacy settings and usage files stay in place. Rebuild scope-specific metadata caches. Read [migration and acceptance](docs/RELEASE_PREPARATION.md) before upgrading or rolling back.

## Connect an agent

Use an absolute path in your client's local stdio configuration.

```json
{"mcpServers":{"anamaaura":{"command":"C:\\tools\\anamaaura-mcp.exe"}}}
```

Try `search` with `{"kind":"port","query":"3000"}` for TCP ownership. Search for `{"kind":"workspace"}`, then pass a returned ID to `get_project_context`. Use `search_content` with `{"query":"compile","extension":"rs"}` to find a source line. The [MCP reference](docs/MCP.md) explains budgets, observation cursors, evidence and legacy client support.

The graph and text catalog are experimental. Git markers and observed file writes cannot establish uncommitted changes. Build tools may have no visible workspace. Text search is lexical. Model-backed semantic search is unavailable. [Benchmarks](docs/BENCHMARKS.md) cover synthetic workloads and retain unsuccessful results.

[Architecture](docs/ARCHITECTURE.md) · [Development](docs/DEVELOPMENT.md) · [Windows CI](.github/workflows/ci.yml) · [Contributing](CONTRIBUTING.md) · [Security reporting](SECURITY.md) · [MPL-2.0](LICENSE) · [Third-party notices](THIRD_PARTY_LICENSES.md)
