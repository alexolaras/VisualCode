# 8. Our own language server client

Accepted, December 2026.

## Decision

`plat-lsp` is written for one job: looking up very many references without losing any. It defines the handful of
protocol messages it needs itself.

## Why

General clients treat an error as "no result", which here means a wire that silently disappears. We saw each of these
happen with real servers:

| What happened | What the client does |
|---|---|
| `ty` refused about 1 in 8 requests when flooded | Keeps at most 64 requests in flight |
| Refusals looked like "no definition": 19,600 calls lost in Django | Asks again, and reports what still fails as a failure |
| Opening files during queries cancelled other queries | Changes documents only when no query is running |
| rust-analyzer finds nothing until it has loaded the workspace | Waits until the server says it is ready |
| One failed download left out every dependency, with no error in any reply | Passes on the server's own warnings |
| rust-analyzer goes on with the old text for a moment after a file is closed | Sends the version on disk before closing |

Every batch of lookups names the version of the file it was made from. If the file has changed since, the whole batch
is discarded.

`lsp-types`, the usual crate for the protocol, had its last release in 2024. It also rejects a whole reply if one URI in
it is unusual.

## Consequences

`tests/chaos.rs` runs the client against a server that refuses, reorders, asks questions back, hangs and crashes. A
second test runs a real rust-analyzer. Change the client only with both passing.
