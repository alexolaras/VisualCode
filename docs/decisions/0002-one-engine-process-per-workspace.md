# 2. One engine process per workspace, with thin clients

Accepted, December 2026. Not built yet.

## Why this needs deciding

Loading a workspace into a language server and resolving everything takes 10 to 40 seconds. The window, the command
line and coding agents all need the result, and agents need it while no window is open.

## Decision

A background process per workspace, `platd`, owns the graph and the language servers. The window, the `plat` command,
the MCP server and the agent hooks are clients. They connect through a named pipe (a Unix socket elsewhere) that only
the current user can open. The process ends 30 minutes after the last client leaves.

## Consequences

- Nothing listens on a network port by default.
- Clients can be replaced or crash without losing anything.
- Library code must never print to stdout, because `plat mcp` speaks a protocol there. A lint enforces this.
