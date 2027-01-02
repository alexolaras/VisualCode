# 17. Wires run between blocks, not behind them

Accepted, December 2026. Adds to [0005](0005-our-own-layout.md) and [0011](0011-what-a-typescript-map-is-made-of.md).

## Why this needs deciding

A wire used to go straight to the height of its target and pass behind every block on the way. On the other side, nobody
could tell which of several wires came out again. Wires that turned in the same gap often lay on top of each other. This
got worse when reads began to count as references ([0015](0015-what-counts-as-a-reference.md)), because that made 1.4 to
2.2 times as many wires.

## Decision

Wires run sideways and upright in the gaps between blocks, like the tracks on a circuit board.

- **Wires of one block run together until they part.** Each wire goes with the larger family: all wires from where it
  starts, or all wires to where it ends. So a function with forty callers takes one track and not forty.
- **A dot marks where wires part.** Without a dot, they only cross.
- **Every such bundle has a track of its own.** Tracks are 8 units apart, or closer if a gap is crowded.
- **A line is wider the more references run through it.**
- **Selecting a block** brings out its own wires on their whole way, and no others.

## How

1. Each bundle takes the shortest way from its block to all others. Corners, other bundles that it has to cross, and
   lanes that belong to someone else make a way longer.
2. In each gap, the bundles get an order in which few of them cross, and then their places.

Both steps use whole numbers only, so every machine draws the same wires. The engine does this and not the window, so
that it can be tested without one. Nothing about it is saved: it depends only on the blocks and wires, and is quick.

## What it changes

In excalidraw, with 8,293 wires:

| | Before | Now |
|---|---|---|
| Wires that pass behind a block | 2,101 | none |
| Wires that lie on another one for a part of the way, without a block in common | 963 | 103 |
| Places where wires cross | 12,496 | 11,311 |
| Time for all of them, on one core of an Apple M3 | | 0.08 s |

## Consequences

- One more wire can move others by a track. When we took one wire out of each scope, 85% of the others there stayed
  exactly where they were, and 98% within 16 units.
- A gap keeps its width however many wires it has. In excalidraw, there are up to 12 tracks next to each other, and no
  two are closer than 3 units. If other code needs more, new layouts could leave more room. Maps that people have
  already could not.
- Two blocks at the same height, with wires that swap sides between them, still share a short stretch. Avoiding that
  takes another corner.
- If blocks have grown until they touch, there may be no way left. Such a wire passes behind them, as before.
- Wires still end at the edge of the block around them. They do not go on to what they are about inside.

## Not chosen

- **A library.** The router in ELK only works together with its layout, which moves blocks. libavoid does what we need,
  but is written in C++ under the LGPL.
- **Curves:** pleasant for a few wires. With hundreds, nobody can tell them apart where they run close to each other.
- **A track for each wire:** no dots needed, but then the most crowded gap in excalidraw would have to hold 38.
