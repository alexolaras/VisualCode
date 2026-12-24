# VisualCode

A live map of a codebase. Zoom from packages down to functions, see what calls what, and see what a change touches.
Every wire on the map comes from a compiler's own understanding of the code, not from guesses.

**Status: early development.** The window opens a folder with TypeScript, JavaScript or Vue code and draws its map, with
wires. Positions are not saved yet, there is no search, and folders with very many files are hard to read.

## What works today

| | Measured | Goal |
|---|---|---|
| Calls that lead where another tool says: TypeScript, in excalidraw | 100% of 32,155 | 99.9% |
| the same for Vue, in element-plus | 99.99% of 7,883 | 99.9% |
| the same for C#, in Jellyfin | 99.99% of 13,507 | 99.9% |
| the same for Rust, in ripgrep | 100% of 9,258 | 100% |
| Opening excalidraw, 278,000 lines: until its 10,919 blocks appear | 0.8 s | 2 s |
| until its wires appear | 14 s | 45 s |
| Frame time while moving around in it, 95th percentile | 13.5 ms | 16.7 ms |
| Wire crossings compared with ELK, worst of ten real scopes | 1.13 times | 1.3 times |

Measured in December 2026 on a 14-core Windows desktop with a 75 Hz display. The two `xtask` commands below and the
layout tests reproduce these numbers. The other tools are an older TypeScript compiler, Vue's released language tools,
`scip-dotnet` and rust-analyzer's own index. The last two share their compiler with the server we ask, so they show that
we lose nothing, not that the compiler is right.

## Languages

| | On the map | You also need | |
|---|---|---|---|
| TypeScript, JavaScript, JSX | yes | | |
| Vue 3 | yes | Node.js | Templates included, also in plain JavaScript |
| C# | next | the .NET 10 runtime, and the SDK your code asks for | Without Razor and Blazor markup |
| Rust | later | rust-analyzer | |
| Python | later | `ty` | Not yet checked against another tool |

The engine reads all of them. "On the map" says whether the window shows them.

## Trust

Opening a folder only reads it. To find wires, a language server has to look at the folder, and such servers may run
programs that they find there. So the window asks first, once for each folder.

The map needs no network. TypeScript's server would normally fetch type packages for plain JavaScript from npm, which
tells npm what a project depends on. We switch that off, and a test makes sure that it stays off.

## Development

You need [Rust](https://rustup.rs) and [Node.js](https://nodejs.org) 22.12 or later. For the accuracy check also the
[.NET SDKs](https://dotnet.microsoft.com/download) 9 and 10. And:

- **Windows:** the C++ Build Tools.
  `winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"`
- **macOS:** `xcode-select --install`
- **Linux:** the [packages that Tauri needs](https://v2.tauri.app/start/prerequisites/#linux)

Then:

```sh
npm ci --ignore-scripts --prefix servers    # the language servers that come with the window
cd ui
npm ci --ignore-scripts
npm run app                                 # opens the window, and reloads it when you change the UI
```

| Command | What it does |
|---|---|
| `cargo test` | Tests everything except the window |
| `cargo xtask corpus` | Downloads four real repositories and the tools to check against, into `.corpus/` (2.5 GB) |
| `cargo xtask accuracy` | Compares our wires in those repositories with what other tools say |
| `cargo test -p plat-engine -- --include-ignored` | Tests the engine with the real TypeScript server |
| `cargo test -p plat-langs -- --ignored` | Tests with the real C# and Vue servers. Needs `cargo xtask corpus` |
| `cargo xtask frames` | Opens excalidraw in the window for half a minute and measures how evenly it draws |
| `npm run check`, `npm test` (in `ui`) | Checks and tests the UI |

`cargo test --workspace` includes the window. It needs `npm run build` in `ui` first, and the packages in `servers`.

## Where things are

```
crates/
  plat-model      names, kinds, hashes and positions that everything else shares
  plat-syntax     what a file declares and refers to, from its syntax tree
  plat-lsp        asks language servers where references lead
  plat-langs      which server to run for each language, and how
  plat-layout     places the blocks of a scope
  plat-engine     turns a folder into a map, using all of the above
apps/desktop      the window
ui                what the window shows
servers           the language servers that the window brings along
xtask             developer tasks
fixtures          inputs for tests
docs/decisions    why things are the way they are
```

`plat` is a working name for the crates. A plat is a surveyor's map.

## License

[MIT](LICENSE)
