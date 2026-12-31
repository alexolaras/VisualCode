# 24. TypeScript's server goes through one project after the other

Accepted, December 2026. Look at it again with each new version of TypeScript.

## Why this needs deciding

A repository often has many `tsconfig.json` files, and the closest one decides what a name such as `~/store` means.
TypeScript's server looks for it when an editor opens a file. We never opened files that some `tsconfig.json` covers,
because the server answers faster about closed ones. But for those, it takes any project that happens to be loaded and
to contain the file.

hoppscotch has a `jsconfig.json` at the top that covers all of it. The server took that for all of its packages, and 22%
of the calls in its components led nowhere.

## Decision

We go through the projects one after the other, and open each file while we ask about it, as an editor does.

- At most 32 files are open at a time for that, those of the same project next to each other.
- One file of each of the last 16 projects stays open, because the server forgets projects without any.
- Files that no `tsconfig.json` covers come last and all together. The server makes up one project for them.
- If the server refuses one file, the others go on.

## Why

| | Calls that lead where another tool says | Until all wires are known, on an Apple M3 |
|---|---|---|
| hoppscotch, 24 `tsconfig.json` files and the like | 77.87%, now 100% | 9 s, now 10 s |
| TanStack Query, 278 | 99.87%, now 99.92% | 25 s, now 26 s |
| NestJS, 155 | 100%, still 100% | 43 s, now 15 s, see [0016](0016-what-implements-what.md) |
| element-plus | 99.99%, still 99.99% | 11 s, now 14 s |
| excalidraw | 100%, now 99.99% | 7 s, still 7 s |

- The answers are those that people get in their editor.
- With all files open at once, the server goes through all of them each time one is opened. In nest, which has 155
  `tsconfig.json` files, it was not done after two minutes.
- Fewer projects are loaded at the same time.

## Consequences

- What a package adds to global types, as with `interface Window`, only counts in the projects that include it. That is
  what TypeScript does. The tool that we compare with takes excalidraw for a single project, and that is why it agrees
  a little less than before.
- The list of what implements a member no longer comes from the server, which only searches loaded projects, see
  [0016](0016-what-implements-what.md).
- Saved wires of TypeScript are looked up again once.
- Two searches still do not always give the same answers. In hoppscotch, two files of one project declare the same global
  names, and the server picks one or the other: up to 0.2% of its answers differ. It was like that before, too.

## Not chosen

- **Open one file per project, and ask about the others closed:** as fast, but a file that two loaded projects contain
  still gets the wrong one.
- **Read the `tsconfig.json` files ourselves:** they extend and refer to each other, and only TypeScript knows all of
  its rules.
