# Changelog

## v0.3.0 Anamorphosis · Unreleased

- Renamed the project to AnamaAura with new CLI and MCP commands and legacy executable aliases.
- Added experimental project, Git, build, TCP and text evidence, typed relations and observation deltas.
- Added structured read-only MCP tools, content budgets, cancellation and desktop project inspection.
- Empty drive lists now disable collection. Text retrieval requires separate, explicit folder authorization.
- Retired the unpublished [v1.0.0 proposal](docs/releases/v1.0.0.md). See [upgrade instructions](docs/RELEASE_PREPARATION.md).

## v0.2.0 — 2026-10-13

Published Windows release with extension/prefix/trigram accelerators,
cost-aware candidate planning, `prefix:` queries, per-volume MFT/USN state,
optional privileged indexing service and differential/index consistency tests.
Long-prefix and combined-filter correctness is verified against linear search.
Peak construction memory is lower in the paired probe; broad queries can still
scan. Existing schema-3 caches and explicit service permissions remain the
documented boundaries. See [benchmarks](docs/BENCHMARKS.md) and
[indexing](docs/INDEXING.md) for limitations.

## v0.1.0 — 2026-10-01

Initial Windows preview: local query DSL, bilingual rule-based compilation,
deterministic ranking, file/application/process/service/window providers,
CLI, stdio MCP and desktop shell. Optional usage history and explicit process
termination confirmation were included.

Detailed historical notes are retained in the
[original changelog](docs/archive/development-notes/changelog-before-v1.md).
