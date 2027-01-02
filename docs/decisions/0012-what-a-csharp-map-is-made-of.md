# 12. What a C# map is made of

Accepted, December 2026. Adds to [0009](0009-csharp-through-roslyn.md) and
[0011](0011-what-a-typescript-map-is-made-of.md).

## Decision

A map of C# code nests projects, namespaces, types and members. Folders and files are no blocks: in C# they mean
nothing, and most people keep one type per file, so a block for the file would only repeat the name of the type.

- **Parts are one block.** That goes for the parts of a partial type, in whichever files they are, and for the two
  halves of a partial method or property.
- **A project stands for its own namespace.** That is the one its `RootNamespace` or its name says, or else the only one
  it has. Its contents lie directly in the project, next to types from other namespaces.
- **Statements outside of any type belong to `Program`,** the class that the compiler makes of them.
- **`using` makes no wire.** It only shortens names. What is used makes its own wires.
- **Labels leave out what most projects have in common:** `Shop.Api` and `Shop.Domain` read `Api` and `Domain`. Their
  keys keep the full name.

A folder can mix languages. A file belongs to the innermost package around it in its own language. If there is none, it
belongs to the innermost one in any language, such as a script in the `wwwroot` of a C# project. All language servers
work at the same time. If one of them fails, the map still has the wires of the others, and says what is missing.

## How we run the server

| What | Why |
|---|---|
| We tell it which projects to open: all those on the map | Left alone, it opens the solution in the root and says nothing about projects that are not in it. Jellyfin has two of those |
| The window brings its own copy | So its version is one that we have checked |
| That copy lies in a folder with a short path | The package hides it so deep that Windows, with its limit of 260 characters, cannot start the part for .NET Framework projects |
| Without translations | We recognise problems by their English text |
| Not asked about names that nothing in the folder has | Those lead outside for certain. In Jellyfin, this nearly halves the time (184 s without it), and the wires stay the same |

## Why

| | Jellyfin, 280,000 lines | Kavita, 790,000 lines |
|---|---|---|
| Calls that lead where a separate indexer says | 99.99% of 13,486 | 100% of 33,287 |
| Blocks | 18,432 | 20,028 |
| References between them, and the wires they become | 42,019 and 8,039 | 60,400 and 7,235 |
| All references resolved after | 101 s | 90 s |

## Consequences

- Most of that time goes into the few lookups that still lead into libraries. One of those takes 65 to 85 ms, because
  the server writes a source file for the library type first. One that stays inside takes 2 ms. The text that the server
  shows for a name would often tell them apart sooner, but not reliably: for extension methods it leaves out where they
  come from. A small program of our own on top of Roslyn could. We need one if saved results do not hide the wait.
- The window grows by 130 MB on disk.
- Loading a project makes MSBuild write its usual generated files into `obj`, as in any C# editor.
- Types without a project file (`.csproj`) get blocks but no wires, and a warning. That includes projects that Git
  ignores, as Unity writes them.
- Requests from a web page to a C# server make no wires. No compiler knows about them.
- Razor files are still not read. The map says how many there are.
- A namespace with more than about 60 types is as hard to read as such a folder. It gets the same groups, see
  [0014](0014-groups-for-containers-with-many-blocks.md).

## Not chosen

- **Folders and files, as for TypeScript:** familiar from the Solution Explorer, but one more level between a namespace
  and its types, and partial types would fall apart.
- **Leaving the server to the user** (`dotnet tool install`): smaller, but then every version behaves a bit differently.
