# 20. Blocks show their signatures once there is room to read them

Accepted, December 2026. Adds to [0011](0011-what-a-typescript-map-is-made-of.md).

## Why this needs deciding

A block only had a name. What a function takes and returns, or what type a property has, was not on the map, though it is
the first thing one wants to know after the name. The next step in the plan is to show it when one zooms in, between the
names from afar and the code itself.

## Decision

- **A signature is what the code says after the name, without the body**: `(id: string): Promise<User>`, `: number`,
  `extends Entity implements Priced`, `= Circle | Square`.
- **It is written as in the code**, apart from line breaks and comments. Nothing is looked up or worked out. If the code
  does not state a type, neither do we.
- **A type in front of the name moves behind it.** So a C# method reads `(int id): Task<Order>`, like in the other
  languages.
- **It is below the name, in smaller and dimmer letters**, in as many lines as the block has room for. If that is not
  enough, it ends with `…`. The side panel has all of it, up to 300 letters.
- **Blocks with contents have it next to their name.** An object type has none then, because what it consists of are the
  blocks inside.
- **It appears when it can be read**, like names do. That is a matter of its size on the screen, not of how wide its
  container is.
- **No block changes its size for it.** Names move up a little to make room even on the lowest blocks.

## How

The parser that finds declarations also cuts out their signatures. It takes them from the syntax tree, so it needs no
language server, and they are there as soon as the blocks are. Several overloads share a block, and the first one speaks
for all.

Names and signatures are two separate texts for each container. Each is made when it can first be read, at most one per
picture, and the ones seen longest ago are dropped.

## What it means in numbers

In excalidraw:

| | |
|---|---|
| Blocks without contents that have a signature | 7,607 of 9,217 |
| Signatures that fit on their block completely | 74% |
| Blocks that would have to grow for a line of their own | 43% of those with one |
| Size of all tiles | 2.5 MB instead of 2.1 MB |
| Places of blocks and ways of wires | unchanged |

Moving around stays at 60 frames per second on an Apple M3.

## Not chosen

- **Make room by making blocks larger.** All of a signature would fit more often. But it would move blocks on every map
  that is saved already, and again whenever a parameter is added.
- **Ask the language server.** It also knows types that the code does not state. But that takes one question per block,
  minutes for a large repository, and a server that may not be allowed to run.
- **Show them depending on the width of the container**, as planned at first. A wide container can have blocks of any size
  in it, so that says little about whether letters can be read.
