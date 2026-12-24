# 1. Language servers decide where wires lead

Accepted, December 2026.

## Why this needs deciding

The map promises that every wire is real. Tree-sitter parses broken code quickly in any language, but it does
not know what a name refers to. We tested the best cheap resolver we could build on top of it (scopes, imports,
unique method names) against compiler output:

| | Wires drawn that are correct | Real wires found |
|---|---|---|
| ripgrep | 78% | 65% |
| tokio | 71% | 49% |
| excalidraw | 94% | 88% |

## Decision

Tree-sitter says where a reference is and what kind it is. A language server says what it points to: rust-analyzer
for Rust, TypeScript's own server for TypeScript and JavaScript, `ty` for Python. The engine joins the two.

The join looks for the smallest declaration that contains the location. It never compares positions of names,
because servers do not agree on them. For `run = () => {}`, TypeScript points at the function, not at `run`.

## Consequences

- `cargo xtask accuracy` compares our wires with SCIP indexes. The bar is 100% for Rust, where both sides are
  rust-analyzer, and 99.9% for TypeScript, where they are two separate compilers.
- Language servers run code from the workspace. They must never start in a folder the user does not trust.
- They need the project's dependencies, and up to 2 GB of memory each. When something is missing they answer less
  without saying so, so the UI has to show how much is resolved.

## Not chosen

- **stack-graphs:** archived by GitHub in 2025.
- **SCIP indexers as the source:** they cannot update a single file, and `scip-python` does not start on Windows.
- **rust-analyzer as a library:** no stable API, and only for Rust.
