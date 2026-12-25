# 11. What a TypeScript map is made of

Accepted, December 2026.

## Decision

A map of TypeScript, JavaScript and Vue code nests packages, folders, files and declarations. A package is a folder
with a `package.json` that has a name. All packages lie next to each other, however deep their folders are.

Three rules keep it small:

- A folder that holds nothing but one other folder is no block of its own. This also removes the `src` that most
  packages have.
- The overloads of a function are one block, together with the function.
- A container shows its contents only when it is large enough on the screen. Until then it shows its name.

Each reference is drawn once: in the scope where it leads from one block to another. The scope is the innermost
container around both ends.

A name that comes from outside makes no wire, even if the code adds to it, as with `interface Window`.

## Why

- Folders mean nothing to TypeScript, but they are how people find their way in a repository.
- Excalidraw has 10,920 blocks and 58,363 references between them. Drawn this way, they become 7,166 wires in 1,613
  scopes.
- Asked about `Window`, the server lists the browser's declaration and every place in the repository that adds to it,
  and not always all of them. Wires to those made packages look dependent that are not, and differed from run to run.
- Opening containers by size on the screen is what makes the map readable. It also limits the work: in Excalidraw, our
  part of a frame takes about 1 ms.

## Consequences

- A second folder next to a lone `src` makes `src` appear, and its contents get a new container. Their keys stay the
  same, because keys contain every folder.
- Folders with more than about 60 blocks are hard to read. They get groups, see
  [0014](0014-groups-for-containers-with-many-blocks.md).
- A constant that is only read makes no wire, except through its import. Neither does a function that is passed on
  without being called, as in `onClick={save}`. So nobody can be sure yet that a block without users is not needed.
- Before the language server has answered, there are no wires and the blocks lie in rows. The first real layout then
  moves them. That happens once, as soon as positions are saved.
