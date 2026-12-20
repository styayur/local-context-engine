# AMCB supplement · fixed retrieval policy

Windows environment and reproduction prerequisites are the same as in the [main report](README.md). Source `38e72d9f036802df082fc847aed6609cc9f53eec`, test checkout `afa4b0f7b52160a1e8bb4c70f3ba146dc9cb1c3f`. See the executable SHA256 and individual results in each capture.

## Task

Given a unique basename and identifier, return the absolute source path and the complete declaration. The corpus has 100 Rust files, 32 lines per file, ten directories and one distinct expected declaration per file. The driver alternates which client goes first, keeps both connections open and checks path and exact line equality. It uses `search_files` then `read_text_file` on the validated path with Filesystem MCP, or one `search_content` call with AnamaAura. Tool execution time includes SDK calls and result selection. Connection, tool listing and tokenization are outside the timer.

| [Recursive run](policy-2.json) | Exact completions | Calls | Argument tokens | Text response tokens | Total retrieval time |
|---|---:|---:|---:|---:|---:|
| Filesystem MCP 1.0.0 | 100/100 | 200 | 6,800 | 24,803 | 10,071.059 ms |
| AnamaAura | 100/100 | 100 | 2,200 | 13,297 | 1,610.668 ms |

The initial [bare filename run](policy-1.json) missed all nested files on Filesystem MCP. Its lack of a recursive glob made it unsuitable for a comparison of successful tasks. The second run used `**/filename` for the same 100 tasks with no exclusions. Both captures remain available.

Use Node 22, the isolated SDK dependencies in the main report and the commands below. Both files must be new. Transient path lengths, generated directory names and background activity affect totals.

```powershell
npm install --prefix target/tokens --ignore-scripts --no-save js-tiktoken@1.0.21
node scripts/policy-compare.mjs target/release/anamaaura-mcp.exe target/policy-1.json --bare
node scripts/policy-compare.mjs target/release/anamaaura-mcp.exe target/policy-2.json
```

The first command invoking the driver intentionally reproduces the failed assertion. The recorded totals are o200k_base token counts for serialized tool names and arguments plus returned text. They exclude duplicate structured fields, schemas, prompts, reasoning, model output and provider billing. This test measures a deterministic retrieval policy. A live model agent could choose different tools, retry or use different context.

## Native linkage check

The [project smoke result](project-smoke.json) comes from a separate disposable Git repository. The test compiles a Rust program that binds to an ephemeral loopback port. It verifies the inferred image-under-root edge, the observed TCP ownership edge and absence of the listener after shutdown. A test log is deliberately supplied as a fixture. No unrelated process names, paths or socket numbers are saved.

```powershell
python scripts/project-smoke.py target/release/anamaaura-mcp.exe
```
