# 21. Blocks show their code when one gets close

Accepted, December 2026. Adds to [0004](0004-pixijs-draws-the-map.md) and
[0020](0020-blocks-show-their-signatures.md).

## Why this needs deciding

The map said what uses what, but not what any of it does. For that, one had to find the file in an editor. The last step
of zooming in should be the code itself.

## Decision

- **A block without contents shows its code from the zoom on where the letters of its name are 32 pixels high.** By then
  the name and the signature take more room than they need, and the code has both.
- **Letters of code always have the same size.** Getting closer shows more of the code instead of larger letters. A block
  that is larger than the screen keeps its code on the screen.
- **At most 16 blocks show it at once**, those closest to the middle of the screen. One that already does stays a bit
  longer than it would take to get in, so nothing flickers.
- **People always see what a block is.** If comments in front of the code leave no room for the name, the block begins
  with the code, and one can scroll up to them.
- **The mouse belongs to the map until someone clicks on some code.** Then the wheel scrolls in it, and dragging selects
  text. Esc or a click anywhere else gives the mouse back. If all of the code is visible, the wheel still zooms.
- **"Read the code" in the side panel opens the code of any block**, also of a file or a class with other blocks inside.
  It lies on top of them until one leaves it. Double-clicking a block without contents does the same.
- **It is the code that the map was made of**, and not what the file says now. So the two always agree, and Refresh
  brings both up to date.

## How

CodeMirror shows the code, in ordinary HTML elements on top of the canvas that follow the same camera. It only draws the
lines that are visible, so even a file with thousands of them is quick. Its styles go into a shadow tree. That way they
need no exception in the window's content security policy.

The colors come from the engine. It parses the file again, which takes at most 30 ms for the largest one in excalidraw.
Keywords, texts, numbers and comments are what the syntax tree says. For names of types and functions, it takes the
references that it knows already. A method alone is not valid TypeScript or C#, so a parser in the window, which only has
that method, would have to guess.

Indentation that all lines have in common is left out, because most blocks are narrow. Numbers are those of the file.
A C# class in several files has all its parts, each with the name of the file.

## What it means in numbers

In excalidraw:

| | |
|---|---|
| Lines of code on blocks without contents | 64% |
| Lines of a block's code: half of the blocks, 90%, 99% | up to 5, 41, 223 |
| Cutting out and coloring the code of all 9,307 blocks | 0.2 s |
| Blocks that show their code at once, in a window of 1280 × 800 at the zoom where that starts | 7 in the middle case, 14 or fewer in 90% |

Nearly all of the other lines are outside of any function or type: imports, and the test cases of files that also have
a few helpers. "Read the code" of the file has them.

Moving around among blocks with code stays at 60 frames per second on an Apple M3, in a window of 1960 × 1456 pixels.
`cargo xtask frames` measures that too now.

## Not chosen

- **Draw the code on the canvas like names.** It would need no elements on top. But one could not select or scroll it,
  and small letters are easier to read when the system draws them.
- **Let the code grow with the zoom like everything else.** A long function would need a zoom at which nothing else fits
  on the screen before anyone could read it.
- **Six blocks at once**, as planned at first. Neighbors have the same size, so some of them would show code and others
  names for no visible reason.
- **CodeMirror's own parsers for colors.** They would have to guess, as said above, and there is none for some languages.
