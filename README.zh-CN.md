# AnamaAura

**Perceive the machine.** 面向 AI 智能体的本地优先机器上下文引擎。

[English](README.md) · [文档](docs/README.md) · [下载](https://github.com/styayur/AnamaAura/releases/latest) · [项目主页](https://styayur.github.io/AnamaAura/)

**v0.3.0 Anamorphosis 开发中。** 已发布的 [v0.2.0](https://github.com/styayur/AnamaAura/releases/tag/v0.2.0) 使用 Local Context Engine 名称。请核对 SHA256SUMS.txt。旧版本空盘符列表会扫描全部固定磁盘。

## 在 Windows x64 构建

安装当前稳定版 Rust MSVC 和 Visual Studio C++ 生成工具。用 PowerShell 执行

```powershell
git clone https://github.com/styayur/AnamaAura
cd AnamaAura
cargo build --release --locked
.\target\release\anamaaura.exe --index-status
.\target\release\anamaaura.exe --json "type:process cargo"
```

CLI 支持中英文规则查询和 [DSL](docs/DSL.md)，保留 `localsearch.exe`。命中返回 0，未命中返回 1，操作失败返回 2。桌面端需要 Node 22、npm 和 WebView2，依次运行 `npm ci --prefix apps/desktop` 与 `npm run tauri:dev --prefix apps/desktop`。

## 授权范围

v0.3 两类范围默认均为空。关闭客户端，备份并按需修改 `%LOCALAPPDATA%\LocalContextEngine\settings.json` 中的对应字段，保留其他偏好设置。也可以在桌面设置的索引页修改。

```json
{"indexedDrives":[],"contentRoots":["D:\\Projects\\example"],"indexBackend":"scan"}
```

- `contentRoots` 同时授权工程元数据和文本片段。请仅选择可以向 MCP 客户端披露的工程目录。客户端可能向外部模型发送结果。
- `indexedDrives` 单独授权整盘名称和路径索引。填入盘符后重启并运行 `anamaaura --backend scan --rebuild-index`。查询过滤不会限制采集。提权 MFT 可能暴露无权列出的文件名。
- 配置和使用历史沿用旧目录。按新范围重建元数据索引。升级或回退前阅读[迁移说明](docs/RELEASE_PREPARATION.md)。

## 接入智能体

将命令替换为本机绝对路径。

```json
{"mcpServers":{"anamaaura":{"command":"C:\\tools\\anamaaura-mcp.exe"}}}
```

用 `search` 和 `{"kind":"port","query":"3000"}` 查 TCP 监听进程。用 `{"kind":"workspace"}` 查工程，将返回的 ID 交给 `get_project_context`。用 `search_content` 和 `{"query":"compile","extension":"rs"}` 查源码行。

实体图和全文检索仍在实验验证。Git 标记及文件写入时间不能证明 Git 工作树状态。无法确认的编译进程归属保留未知。无需模型或 GPU，尚未提供语义检索。

[MCP 工具](docs/MCP.md) · [架构](docs/ARCHITECTURE.md) · [基准](docs/BENCHMARKS.md) · [安全](docs/SECURITY.md) · [MPL-2.0](LICENSE) · [第三方许可](THIRD_PARTY_LICENSES.md)
