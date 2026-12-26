# Third-party licenses

AnamaAura (formerly Local Context Engine) is [MPL-2.0](LICENSE) licensed, matching the Rust workspace
metadata. The [license text](https://www.mozilla.org/en-US/MPL/2.0/) governs the
project; an earlier README incorrectly identified it as MIT.

The desktop package and its root lockfile entry now declare MPL-2.0, matching
the existing repository LICENSE, Rust workspace and desktop Rust crate. This
corrects stale metadata after the earlier MPL adoption; no separate desktop
license or external non-bot contributor was found in the review. Earlier
versions retain any permissions already granted under their own terms. This
alignment does not relicense dependencies or retroactively change releases.

Cargo.lock and the desktop package lockfile record the dependency inventory.
Dependencies retain their own licenses. This document is not a complete
installer notice bundle: review the exact linked/shipped components, upstream
notices and source obligations before distributing a release artifact.

Renovate and zvec-grep were design references, not framework dependencies. No
upstream implementation was copied or bundled in the planner upgrade. There
is no runtime or Rust crate dependency on CodeForge Engine. Its former external
CI integration has been retired.

## Text discovery in 0.3

The project uses the [ripgrep](https://github.com/BurntSushi/ripgrep) ignore matcher
(`ignore` 0.4.35 and `globset` 0.4.22, Unlicense OR MIT). The lockfile also
pins `bstr` 1.14.0 and `crossbeam-deque` 0.8.8 (MIT OR Apache-2.0),
`walkdir` 2.5.1 and `same-file` 1.0.6 (Unlicense/MIT). Preserve their
upstream notices when redistributing. The separate SDK and Filesystem MCP
comparison uses an isolated npm installation and is excluded from the product.

## Optional Cognition experiment

The non-default project-journal feature uses rusqlite 0.44.0 and libsqlite3-sys
0.41.0 (MIT bindings) with bundled SQLite. See the [SQLite public domain
statement](https://sqlite.org/copyright.html). This feature is for isolated
host tests. Preserve the bindings' notices and review the linked build before
any redistribution. No dependency is added to the default executable graph.
