# VisualCode

A live map of a codebase. Zoom from packages down to functions, see what calls what, and see what a change touches.
Every wire on the map comes from a compiler's own understanding of the code, not from guesses.

**Status: early development.** The window opens a folder with C#, TypeScript, JavaScript or Vue code, or a mix of them,
and draws its map, with wires. While you or a program change the code, the map follows. When you open the folder again,
the map is there at once, and every block is where it was. Large classes and folders are divided into groups, such as
`get… methods` or `A–F files`. Wires run in the gaps between blocks and on into each container, so you can follow each
one to the function it is about. You can find any block by its name, see what uses it and what it uses, read its code,
and open it in your editor. You cannot search the code itself yet.

## What works today

| | Measured | Goal |
|---|---|---|
| Calls that lead where another tool says: TypeScript, in excalidraw | 99.99% of 32,118 | 99.9% |
| the same in NestJS | 100% of 6,575 | 99.9% |
| the same in TanStack Query | 99.92% of 20,956 | 99.9% |
| the same for Vue, in element-plus | 99.99% of 7,500 | 99.9% |
| the same for Vue, in hoppscotch | 100% of 10,735 | 99.9% |
| the same for C#, in Jellyfin | 99.99% of 13,486 | 99.9% |
| the same for C#, in Kavita | 100% of 33,287 | 99.9% |
| the same for Rust, in ripgrep | 100% of 9,258 | 100% |
| Values that are read, in the same places without Rust, worst of seven | 99.94% of 9,882 | 99.9% |
| Opening excalidraw, 278,000 lines: until its 10,919 blocks appear | 0.7 s | 2 s |
| until its wires appear | 16 s | 45 s |
| Opening it again: until all of that appears | 0.9 s | 1 s |
| Opening Jellyfin, 280,000 lines: until its 18,431 blocks appear | 1.3 s | 2 s |
| until its wires appear | 115 s | |
| Opening it again: until all of that appears | 1.1 s | |
| Frame time while moving around in it, 95th percentile | 13.5 ms | 16.7 ms |
| Wire crossings compared with ELK, worst of ten real scopes | 1.13 times | 1.3 times |
| Wires that pass behind a block, of 8,293 in excalidraw | none | none |

Measured in December 2026 on a 14-core Windows desktop with a 75 Hz display. The two `xtask` commands below and the
layout tests reproduce these numbers. The other tools are an older TypeScript compiler, Vue's released language tools,
`scip-dotnet` and rust-analyzer's own index. The last two share their compiler with the server we ask, so they show that
we lose nothing, not that the compiler is right.

When someone saves a file of excalidraw, its blocks follow after 0.2 seconds, and its wires after 0.3. That is on an
Apple M3, and `cargo xtask live excalidraw` measures it.

## Finding your way

| | |
|---|---|
| Move around | Drag the map. Zoom with the wheel |
| Look into a block | Double-click it. On the empty map, that shows everything again |
| Find a block | **Ctrl+F**, or **⌘F** on a Mac, then a part of its name, or `gEAC` for `getElementAbsoluteCoords`, or `App.render` for a method of a class |
| Read the code | Zoom in until the blocks show it, or double-click one. For a file or a class, click it and choose **Read the code** on the left |
| Scroll it and copy from it | Click on the code. **Esc** or a click anywhere else gives the mouse back to the map |
| Change it | Click a block, then **Open in …** on the left, or press **Ctrl+E** (**⌘E**). In the code on the map, click on the number of a line |
| See what depends on a block | Click it. The list on the left has all users, and a click on one of them flies there |

When you get closer, a block also says what the code has after its name: the parameters and the result of a function, the
type of a property, or what a class extends. If it does not fit, click the block to read it on the left. Even closer, its
code takes the place of that.

The map follows the code by itself. When someone saves a file, its blocks change first, and then the wires from and to
them. After a few seconds without another change, language servers check all other wires again, and "Checking wires"
stands below the map until they are done. Nothing that was there moves. Decision
[27](docs/decisions/0027-the-map-follows-the-code.md) has the details. If something is missing all the same, **Refresh**
reads everything again.

Your editor also opens the folder of the map, or the closest solution if it is Rider, unless that is open already. The
map finds Visual Studio Code, Cursor, VSCodium, WebStorm, IntelliJ IDEA and Rider. If you have several, it remembers
for each language which one you used last. So far, we have only tried Visual Studio Code and Rider, both on macOS.

On the left of a block are the wires of those who use it, and on the right those to what it uses. Wires of one block run
together until they part. A dot marks where they do, and without one they only cross. The larger dots on the sides of
packages, files and classes are pins: wires go on through them to what they are about.

The 150 wires on the screen that stand for the most references are strong, and all others faint. Zoom in, and lighter
ones get their turn.

If you click a block, green wires lead to those who use it, and orange ones to what it uses, all the way to the other
end.

For a package, a folder or a class, the lists have everything that leads in or out, with the blocks inside that it is
about. That is how to see which calls a wire on the map stands for.

The lists contain calls, imports, types, reads and writes. A function that is passed on without being called, as in
`onClick={save}`, counts as read. A call through an interface leads to the interface. The classes behind it have a list of
their own, "May be used by", with everyone who may end up there. Decisions
[15](docs/decisions/0015-what-counts-as-a-reference.md) and [16](docs/decisions/0016-what-implements-what.md) have the
details.

## Languages

| | On the map | You also need | |
|---|---|---|---|
| TypeScript, JavaScript, JSX | yes | installed packages | |
| Vue 3 | yes | Node.js, installed packages | Templates included, also in plain JavaScript |
| C# | yes | the .NET 10 runtime, the SDK your code asks for, and restored packages | Without Razor and Blazor markup |
| Rust | later | rust-analyzer | |
| Python | later | `ty` | Not yet checked against another tool |

The engine reads all of them. "On the map" says whether the window shows them.

In a repository with several TypeScript packages, wires lead from one to the code of the other, even where
`package.json` leads to built files. Decision [25](docs/decisions/0025-packages-lead-to-their-code.md) says how.

If packages are missing, so are wires. Then "Wires are missing" stands below the map. Click it to see which packages
those are and how to install them. If they were there the last time, code that has not changed keeps its old wires. The
details are in decision [23](docs/decisions/0023-the-map-says-when-wires-are-missing.md).

## Trust

Opening a folder only reads it. To find wires, a language server has to look at the folder, and such servers may run
programs that they find there. So the window asks first, once for each folder.

For C#, that includes the build files of your projects. MSBuild then writes a few generated files into `obj`, as it does
in any C# editor.

The map needs no network. TypeScript's server would normally fetch type packages for plain JavaScript from npm, which
tells npm what a project depends on. We switch that off, and a test makes sure that it stays off. C#'s server would run
`dotnet restore`. We switch that off too, and the window says where packages are missing. Only a project that asks for
an MSBuild SDK of its own can still make .NET download that one.

## What is saved

Your maps are saved on your computer, in the app's own data folder, and never next to your code. They hold the names of
files, types, functions and missing packages, and where the blocks are, but no source code. To remove them, delete this
folder:

| | |
|---|---|
| Windows | `%LOCALAPPDATA%\io.github.alexolaras.visualcode\maps` |
| macOS | `~/Library/Application Support/io.github.alexolaras.visualcode/maps` |
| Linux | `~/.local/share/io.github.alexolaras.visualcode/maps` |

If nothing has changed since the last time, no language server is started. Otherwise the window shows what it knows and
searches again in the background.

## Development

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 22.12 or later and the
[.NET SDK](https://dotnet.microsoft.com/download) 10. For the accuracy check also the .NET SDK 9. And:

- **Windows:** the C++ Build Tools.
  `winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"`
- **macOS:** `xcode-select --install`
- **Linux:** the [packages that Tauri needs](https://v2.tauri.app/start/prerequisites/#linux)

Then:

```sh
cargo xtask servers                         # the language servers that come with the window
cd ui
npm ci --ignore-scripts
npm run app                                 # opens the window, and reloads it when you change the UI
```

| Command | What it does |
|---|---|
| `cargo test` | Tests everything except the window |
| `cargo xtask servers` | Installs the language servers, or brings them up to date |
| `cargo xtask corpus` | Downloads eight real repositories and the tools to check against, into `.corpus/` (4.5 GB). With a name such as `excalidraw`, only that one |
| `cargo xtask accuracy` | Compares our wires in those repositories with what other tools say |
| `cargo xtask live excalidraw` | Changes files of that repository at random while a map of it is open, and compares the map with a new one |
| `cargo test -p plat-langs -p plat-engine -- --ignored` | Tests with the real language servers |
| `cargo xtask frames` | Opens excalidraw in the window twice, for a minute in all, and measures how fast that is and how evenly it draws. The window stays in front of all others |
| `npm run check`, `npm test` (in `ui`) | Checks and tests the UI |

`cargo test --workspace` includes the window. It needs `npm run build` in `ui` first, and the language servers.

## Where things are

```
crates/
  plat-model      names, kinds, hashes and positions that everything else shares
  plat-syntax     what a file declares and refers to, from its syntax tree
  plat-lsp        asks language servers where references lead
  plat-langs      which server to run for each language, and how
  plat-layout     places the blocks of a scope, and finds a way for each wire
  plat-store      keeps maps between two runs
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
