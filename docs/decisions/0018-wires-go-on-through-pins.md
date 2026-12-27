# 18. Wires go on through pins to what they are about

Accepted, December 2026. Adds to [0011](0011-what-a-typescript-map-is-made-of.md) and
[0017](0017-wires-run-between-blocks.md).

## Why this needs deciding

A reference was drawn in one place only: in the innermost container that has both ends. So a wire ended at the edge of a
package or a file, and the map did not show which function inside was meant. Inside, nothing told a function that the
whole repository uses from one that nobody uses.

## Decision

A reference is drawn in every container on its way. It leaves each container around its start through a pin on the right
side, crosses over to the other part of the map, and enters each container around its end through a pin on the left.

- **Left is who uses it, right is what it uses.** This now goes for all wires and blocks, not only for pins. So the
  direction of a wire can be seen without arrows. Before, a wire took whichever side was closer.
- **Wires through pins are fainter** than those between two blocks of the same container. There are more of them, and
  most code uses something from elsewhere.
- **Selecting a block brings out its references on their whole way**, in as many containers as that takes, and how many
  there are decides how wide the lines are. All other wires step back.
- **A wire that ends at a container without going on** is about the container itself. An example is a type that is used
  by its name.
- **Pins do not move blocks.** What happens outside of a container has no influence on the places inside.

## How

The engine counts references for each step of their way, just as it did for the one scope before. Containers have their
pins at half their height, where wires have always ended. The contents move down by less than one unit, so that this
height is a whole number for them too. That way the two halves of a wire meet exactly.

For a selected block, the engine follows only the references that begin or end in it. That is a question of its own,
because a wire on the map can stand for the references of many blocks.

## What it changes

In excalidraw:

| | Before | Now |
|---|---|---|
| Wires between two blocks of a container | 8,293 | 8,293 |
| Wires to and from pins | | 12,729 |
| Places where the first kind cross each other | 11,311 | 11,907 |
| Places where any wires cross | 11,311 | 40,223 |
| Wires that lie on an unrelated one for a part of the way | 103 | 267 of all 21,022, for at most 28 units |
| Time to find the ways of all wires, on one core of an Apple M3 | 0.08 s | 0.15 s |
| Time to follow all references of a block | | under 1 ms |

Fixed sides cost little, because 98% of the wires went from left to right already.

## Consequences

- There are 2.5 times as many wires to draw. Moving around stays at 60 frames per second on an Apple M3.
- A change outside can move wires inside a container, though not blocks. When we took one wire out of each scope, 84% of
  the others there stayed exactly where they were, and 96% within 16 units.
- A wire that leads backwards has to go around both of its blocks.
- One pin stands for everything that enters on its side. Which reference comes from where only shows once a block at
  either end is selected.

## Not chosen

- **Pins only for the selected block.** Quieter, but then nothing shows at a glance which parts of a file others use.
- **One pin for each block that is used from outside.** It would say more, but popular files would need dozens, and a
  wire outside would have to end at each of them.
