# 13. What is saved about a folder, and when it is used again

Accepted, December 2026. Builds the second half of [0005](0005-our-own-layout.md), and the storage part of
[0006](0006-memory-and-sqlite.md).

## Decision

Each folder has one SQLite file in the app's local data folder. Nothing is written into the folder with the code. The
file holds two things:

- **Where the references lead**, for each source file: the blocks, by symbol key.
- **Where the blocks are**, relative to the block around them.

It does not hold the syntax trees or what we read from them. Reading and parsing everything again is quick, and it is
the only way to know what has changed.

Opening a folder shows the saved wires at once. A language server only runs if something that its answers depend on has
changed: a source file in its language, the version or settings of the server, manifests and build files, what is
installed in `node_modules`, what `dotnet restore` has left, or the .NET SDKs on the computer. Then all files in that
language are looked up again while the map can be used already, and the old wires are replaced once that is done.

**Refresh** reads the folder again and looks up everything, for changes that this list misses. One example is code that
Git ignores.

## How blocks keep their places

| What happens | What the map does |
|---|---|
| Nothing | Every block is exactly where it was |
| A block is new | It goes to a free place near the blocks it has wires with. Nothing else moves |
| A block grows over another one | The lower one moves down |
| A block disappears | It leaves a gap. If it returns within 90 days, as after a switch of branches, it gets its place back, unless another block is there now |
| A block is renamed, or moves to another container | It counts as new |
| A folder appears around blocks, because a package now has a second one | They stay where they are in relation to each other |
| A server fails | Its old wires stay, with a warning. New blocks in that language get their final place after a search that works |

A place counts as final only once the wires of the block are known. Before that, new blocks stand in rows.

Maps get slowly harder to read this way. If a part of the map has more than twice as many crossings as a new layout
would, the window offers to tidy up. That changes only those parts, and it can be undone.

## Why all files again, and not only the changed ones

A change in one file can change where references in another one lead, for example if a function now returns another
type. Which files are affected is hard to find out, and a mistake would leave wrong wires on the map without any sign of
it. The old wires bridge the time that the full search takes.

## Consequences

- A test checks the rule behind this: after any change, a saved map ends up with the same wires as a new one.
- Program versions that change what a block is, or where a name leads, have to raise `RULES` in `setup.rs`.
- A saved map tells what the code is made of: names of files, types and functions. It stays on the computer, but it
  outlives the folder it is about. Nothing removes old ones yet.
- Two windows can show the same folder. Whichever saves last wins.
- A damaged file is put aside, and one from a newer version is left alone. Both times the window says so and draws the
  map anew.
