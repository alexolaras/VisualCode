# 23. The map says when wires are missing, and why

Accepted, December 2026. Adds to [0011](0011-what-a-typescript-map-is-made-of.md) and
[0013](0013-what-is-saved-about-a-folder.md).

## Why this needs deciding

TypeScript's language server reports no error if it cannot find a package. The wires that need it are not there, and the
map looks complete. That is worse than no map: someone asks what uses a function, sees that nothing does, and deletes
it.

| Our own `ui` folder and excalidraw | References on the map |
|---|---|
| `ui`, packages installed | 1,776 |
| `ui`, without `node_modules` | 1,711 |
| excalidraw, its packages linked to each other | 66,042 |
| excalidraw, without those links | 44,128 |

Until now, the map compared `package.json` with `node_modules`. That said almost the same about both versions of
excalidraw, and nothing at all in some other cases below.

## Decision

- **The answers of the server decide what is missing.** Asked about an import that it cannot find, it leads back to the
  import itself. In `ui`, no import does that with packages, and all 53 that name one do without. We count those, and
  then look at the folder only to find out why.
- **The warning says what to do.** It names the command of the package manager that the project uses, and the folder to
  run it in.
- **It is where the question is.** Below the map, it says "Wires are missing" instead of "1 warning". A selected block
  says it above its lists, and the list of its users is not shown as empty. Before the first search, the question
  whether to trust the folder says which packages to install first.
- **Old wires stay if packages disappear.** Code does not change its meaning because someone deletes `node_modules`. In
  files that are still the same, references that now lead nowhere keep the target that they had. That saves 99.4% of the
  references in excalidraw, and the map says that it does this. The same goes for C# projects that are no longer
  restored.
- **References that lead nowhere do not count as found.** The percentage below the map used to include them.

| What the server cannot find | What the map says |
|---|---|
| Packages that some `package.json` around the code asks for | How many there are, and `npm install`, or the same with pnpm, Yarn or Bun |
| Packages in archives, as with Yarn's Plug'n'Play | That the server cannot read those, and which setting helps |
| A package in the same folder that leads to its built files | That nothing shows who uses it. Before, this looked like 100% found. Only if we cannot find its code, see [0025](0025-packages-lead-to-their-code.md) |
| Other names, such as `@/store` | That no `package.json` or `tsconfig.json` says what they are |

There is no warning about packages without types, pictures, styles, or what comes with Node.js. If less than one import
in a hundred leads nowhere, it is a warning like any other. Most repositories have an example somewhere that nobody has
installed.

## What it costs

- An old wire can be wrong if the code at its other end has changed since, in a way that only shows with the packages.
  The next search with packages corrects that.
- Before the first search, all we have is a guess from `package.json`. It leaves out packages in the same folder,
  because a `tsconfig.json` can lead to those as well.
- Files that a tool has yet to generate, such as `./generated/client`, are missing without a warning.
- All saved maps are searched once more, because they do not say yet what was missing.

## Not chosen

- **Keeping the old map as it is until the packages are back.** Changes to the code would not show for as long as that
  takes.
- **Installing packages ourselves.** That runs programs from the internet and changes the user's folder.
- **A limit for how far the percentage may drop.** Our plan had 10 points. Excalidraw lost a third of its references with
  a drop of 8, because most names in code lead to the language itself or to its own file.
