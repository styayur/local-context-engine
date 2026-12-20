# Windows native comparison

[Raw observations](native.json) on the [AMCB Windows host](README.md). Source 38e72d9f036802df082fc847aed6609cc9f53eec. Checkout at capture d91aa78a5af1214ec1c6486a800dc6f5b46ab829. Every trial starts a fresh process and includes exit, output decoding and verification. There are no warmups. CPU and disk contention can affect this small run.

| Task and interface | Exact hits | P95 ms |
|---|---:|---:|
| Filename · Everything 1.4.1.1032 filtered file-list export | 20/20 | 164.1938 |
| Filename · AnamaAura MCP | 20/20 | 513.8148 |
| Filename · osqueryi 5.24.1 file table | 20/20 | 733.1385 |
| TCP listener PID · AnamaAura MCP | 20/20 | 793.5256 |
| TCP listener PID · osqueryi listening_ports | 20/20 | 777.7146 |

The [driver](../../../scripts/native-compare.py) rotates execution order. All clients receive the same directory with 20 Rust filenames. Each run must return the one matching absolute path. The two TCP clients verify the same newly bound loopback endpoint against the driver PID. No service is installed. Everything runs its [one-shot EFU export](https://www.voidtools.com/support/everything/command_line_options/) with a filename filter in the fixture only. This measures scoped export, not Everything's resident indexed query speed. No composite ranking is meaningful. The 100 ms MCP goal applies to a warm connection. Keep long-running clients connected.

## Reproduce

Use Windows x64 and Python 3.15.2. Obtain the official portable archives separately and check the release hashes and Authenticode signatures before use. The original run verified both digests and both application signatures. No third-party binaries are redistributed.

- [Everything portable x64](https://www.voidtools.com/downloads/) 1.4.1.1032, archive SHA256 `698df475ec44e638f66f1b6a32d28fea613cec78d3b6310e6abe53431eeb940c`
- [osquery Windows x86_64](https://github.com/osquery/osquery/releases/tag/5.24.1) 5.24.1, archive SHA256 `a71d6d3f57b9fb051988c341fd5186c548fcf83bc94f73cc2cc0a83d702391e9`

```powershell
cargo build --release --locked -p search-mcp
python scripts/native-compare.py target/release/anamaaura-mcp.exe C:/tools/Everything/Everything.exe C:/tools/osquery/osqueryi.exe target/native-comparison.json
```
