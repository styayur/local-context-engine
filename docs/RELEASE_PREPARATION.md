# AnamaAura v0.3.0 · Anamorphosis

**Unreleased.** The former [v1.0.0 draft](releases/v1.0.0.md) is retained for historical evidence. Its unpublished, asset-free GitHub draft was withdrawn. The original v0.1.0 and v0.2.0 tags and downloads retain their identities.

## Moving from Local Context Engine

1. Close clients and the desktop. Back up settings.json and usage.json from `%LOCALAPPDATA%\LocalContextEngine`. Keep the old binaries and cache for rollback.
2. Install AnamaAura separately or extract to a new directory. The Tauri identifier stays stable. Do not overwrite a running installation. Old executable aliases are included in the portable bundle. Verify launch and preferences before removing the old desktop.
3. Existing explicit drive selections remain. Missing, invalid or empty selections disable drive indexing. Review any explicit drive-wide access. Text and project discovery require a separate contentRoots list of local absolute directories. Close and restart all clients after changing authorization.
4. Rebuild metadata with the same backend you intend to use. The cache namespace is new. Legacy schema-3 files remain intact. MCP only loads scan metadata. Use `anamaaura --backend scan --rebuild-index` and check the corresponding `--index-status`. Old clients can interpret an empty list as full access. Restore reviewed settings before starting any old client.
5. The optional service retains the SCM name lce-index-service and the v1 pipe. Never register a SYSTEM executable in a user-writable folder. In an administrative maintenance window stop and remove the old registration with the old binary, install the verified new binary from an administrator-controlled directory, start and check `anamaaura --service-status`. Roll back by reversing that sequence. The service account has a separate profile and scope. Never copy user content grants into it.

### Restoring the published desktop

Keep a byte-for-byte backup before starting v0.2. Its Rust settings serializer
can return `zh-cn` or `en-us` while the old WebView looks up `zh-CN` and
`en-US`. If the old window is blank, close it and set only `language` to
`system` in a working copy of the reviewed settings. Keep an explicit drive
list. Verify the search field and preserve the original for AnamaAura.
Record an unchanged-profile rendering failure separately even if this manual
recovery succeeds. Neither release replaces the historical installer.

## Publication gates

Record exact commit, hardware, Windows build, compiler and raw results. Require protected main CI, native Windows install and upgrade from published v0.2, rendering and uninstall, service and ACL checks across accounts, volume recovery, 24-hour stability, security and notice review, and reproducible benchmark evidence. Keep all failed cases. A test using a legacy JSON fixture only proves settings compatibility.

Only after qualification, build the reviewed tag via [Release Windows build](../.github/workflows/release.yml). The expected assets are `anamaaura-windows-x64-v0.3.0.zip`, `anamaaura-desktop-v0.3.0-setup.exe` and `SHA256SUMS.txt`. Download each published file, recompute its SHA256, verify against the signed-off build inventory, repeat the smoke tests and check Latest. Never replace a published artifact.
