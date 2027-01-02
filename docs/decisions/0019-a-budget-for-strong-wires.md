# 19. Only the 150 heaviest wires on the screen are strong

Accepted, December 2026. Adds to [0018](0018-wires-go-on-through-pins.md).

## Why this needs deciding

All wires had the same color and opacity. A wire that stands for 25,000 references looked much like one that stands for a
single import, only a little wider. To keep the many quiet, all of them had to be faint. So the first look at a large
repository showed an even net, and nothing in it said where to look.

## Decision

- **The 150 wires on the screen that stand for the most references are drawn at full strength.** All others have 15% of
  it. If there are fewer than 150, all are strong.
- **It depends on the view, not on the container.** Zoom in, and lighter wires get their turn, because heavier ones have
  left the screen.
- **A line that several wires share is as strong as the heaviest of them.** A dot is strong only if at least two strong
  wires part there.
- **Wires through pins are never among the 150.** They only go on with one that counts in another container. The pins
  themselves stay visible.
- **While references of a selected block are shown, no other wire is strong.**

## How

Each wire has a rank: its place among all wires of the map, from the most references to the fewest. This is known as soon
as the map arrives, and it never changes while someone moves around. For each picture, we look for the rank of the 150th
wire on the screen. The graphics card gets this one number and compares it with the rank of each line. Nothing has to be
sent again when the view changes.

Whole containers come and go when the camera moves, and with them dozens of wires at once. If all others followed in the
same moment, they would flicker. So there are two kinds of soft edge: ranks shortly after the last strong one are in
between, and the number itself follows the view with a delay of about 100 ms.

## What it changes

In excalidraw, in a window of 1280 × 800:

| | Before | Now |
|---|---|---|
| Wires at full strength when all of the map is shown | 251 | 150 |
| Places where these cross each other | 731 | 331 |
| Views of a single container in which some wires are faint, of 1,586 | | 10 |
| Times a wire on the screen gains or loses more than half of its strength from one picture to the next, in 40 fast dives into the map | | 464 of 616,691 (7,184 without the delay) |
| Work to find the 150 for a picture, on an Apple M3 | | 0.05 ms |

Moving around stays at 60 frames per second. To rank half a million wires takes 0.1 s, once for each map.

## Consequences

- What matters most at the top is what the largest containers do with each other. Rare but important wires, such as the
  only one between two packages, can be faint there. They are still drawn, and selecting a block brings them out.
- Wires that a change adds or removes will have to be strong too, once the map shows changes.
- The number 150 is a guess that looks right in one repository. It is a single constant.

## Not chosen

- **A limit for each container.** Easier, but a screen with ten open containers would again have hundreds.
- **Leaving light wires out.** Then a block without strong wires looks as if nobody used it.
- **Opacity that grows with the number of references.** Most wires stand for one or two, and few for thousands. So
  either all are faint, or all are strong.
