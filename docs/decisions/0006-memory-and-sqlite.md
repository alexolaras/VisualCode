# 6. The graph lives in memory, with SQLite on disk

Accepted, December 2026. Built, except that facts are not stored: see [0013](0013-what-is-saved-about-a-folder.md).

## Decision

The engine keeps the graph in plain Rust structures, one part per source file. When a file changes, its part is
replaced as a whole. SQLite stores what should survive a restart: extracted facts, resolved targets and the positions
of blocks. The database lives in the app's data folder, never in the repository.

## Why

A large library like tokio comes to about 8,000 blocks. That fits in memory many times over, and the questions we ask
(who calls this, what is inside that) are simple lookups. A graph database would add a query language and a
dependency without solving a problem we have. The best-known embedded one, Kùzu, was archived in 2025.

## Consequences

- Blocks are identified by symbol keys that contain no line numbers, so saved data survives edits.
- We write our own migrations.
