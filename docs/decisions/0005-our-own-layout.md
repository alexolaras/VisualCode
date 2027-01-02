# 5. Our own layout: computed once, then left alone

Accepted, December 2026. Built, see also [0013](0013-what-is-saved-about-a-folder.md).

## Why this needs deciding

People find their way on a map because things stay where they are. Layout libraries do not keep them there: after one
small edit, ELK moved 46 to 69% of the blocks in a scope, and 27 to 53% in its interactive mode.

## Decision

A scope is laid out once, when it is first seen. After that, positions are saved data. New blocks are placed around
the existing ones, which do not move unless the user asks for a fresh layout.

The first layout is our own code, in the classic four steps: turn around the wires that form cycles, assign columns
(network simplex), order each column, and choose heights (Brandes and Köpf). It uses whole numbers only and nothing
random, so every machine draws the same map. A test compares fingerprints on all three platforms.

## Why not a library

- **ELK** is licensed EPL or GPL and written in JavaScript, while the engine needs to do layout without a window. It is
  still our yardstick. On ten real scopes, our layouts have between 0.69 and 1.13 times as many crossings, and wires
  are 12 to 73% shorter.
- **rust-sugiyama** gave good results on small scopes, but did not finish a real one with 133 blocks in 50 seconds.

## Consequences

- We maintain about 1,000 lines of layout code.
- Without fresh layouts, a map gets slowly worse. The engine has to measure that and offer to tidy up.
