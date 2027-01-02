# 25. Packages in the folder lead to their code, not to what is built from it

Accepted, December 2026. Adds to [0023](0023-the-map-says-when-wires-are-missing.md) and
[0024](0024-typescript-projects-one-after-the-other.md). Look at it again with each new version of TypeScript.

## Why this needs deciding

When one package of a repository imports another, `package.json` often leads to what is built from that, such as
`dist/index.d.ts`. TypeScript's server then leads there too, or nowhere if nobody has built it. Until now, the map only
said so. But who uses the shared package is just what people want to know before they change it.

At least 11 of 30 public repositories with several packages are like that. TanStack Query is not one of them, but most
of its examples are: they lack a setting that its packages have, and we had not noticed.

## Decision

We show TypeScript's server some config files that are different from those on the disk, or not there at all. Nothing is
written to the folder.

- **We make up a project for each such package, and all that need it refer to it.** TypeScript takes the code of
  projects that a `tsconfig.json` refers to for what is built from them. It also reads that code by the rules of the
  package, so names such as `~/cart` mean the right thing.
- **Where that is not enough, `package.json` leads to the code.** That is so for `dist/index.d.mts` built from
  `index.ts`, for names that a bundler has made up, for packages without a `tsconfig.json`, and for files that no
  `tsconfig.json` covers.
- **What is built from what is a guess.** `dist/esm/web.js` comes from `web.ts` or `web/index.ts`, in `src`, `lib`,
  `source` or the package itself. If there is none, we look for the name that others import, as in `@shop/core/web`. If
  we find nothing, the warning stays.
- **If the server dies, we ask again without all this.**

## Why

| | References on the map | Until all wires are known, on an Apple M3 |
|---|---|---|
| hoppscotch | 85,014, now 96,195 | 9.3 s, now 9.5 s |
| TanStack Query | 84,129, now 93,730 | 22.7 s, now 27.8 s |
| excalidraw | 119,354, now 119,684 | 6.8 s, now 7.4 s |
| element-plus and NestJS | the same | the same |

The tools that we compare with do not know these references, so we checked them in other ways:

- In a copy of TanStack Query, we removed the setting that leads its packages to their code. Without this decision,
  that changes 29,044 of 220,726 answers. With it, 13, and 11 of those are in tests that import their own package by
  its name.
- In a copy of hoppscotch, we made each `package.json` lead to the code. Wherever that finds something, we find the
  same, except for two answers that change from run to run. We find 5,000 more, because those need the rules of the
  package.

## Consequences

- It makes no difference whether the files are built. An editor may show the built file instead of the code.
- Which project a file belongs to must not change. A file that is in a project that others refer to counts as part of
  that one, so there is a second made-up project in between, which the server may not load.
- The server loads a whole project as soon as its `tsconfig.json` is opened. So we open them empty, and then send what
  is in them.
- We have seen TypeScript 7.1.2 crash when a `package.json` was open that a project includes, and then a file that is
  in no project. That is why a package that imports itself by its own name, as some tests do, still leads to what is
  built.
- Packages that only say `"./*": "./dist/*.mjs"` still lead nowhere. We have seen that in one repository, n8n.
- Saved wires of TypeScript are looked up again once.

## Not chosen

- **`paths` in each `tsconfig.json`:** they replace those that it inherits, and only TypeScript knows which those are.
- **Only change `package.json`:** simple, but the code of a package is then read by the rules of the one that imports
  it. Each open one also makes the server slower: with 28 of them, TanStack Query took 8 s longer.
- **Follow the imports ourselves:** that finds the class, but not the methods that are called on it.
- **Build the packages:** that runs their build scripts and changes the user's folder.
