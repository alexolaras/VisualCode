# 10. Vue through TypeScript's content mappers

Accepted, December 2026. Look at it again when Vue's language tools 4 are released.

## Why this needs deciding

`.vue` files are neither TypeScript nor JavaScript, so TypeScript's server ignores them. Vue's released tools change that
with plugins and patches for TypeScript 6. TypeScript 7 is a native program and has no place for those.

TypeScript 7.1 has an official way instead: a "content mapper" is a program that turns a file into TypeScript and says
which part came from where. Vue's is `@vue/content-mapper`. It is still an alpha release.

## Decision

We use that mapper with the TypeScript server we run anyway, and bring our own copy of it. The project stays untouched:
the server gets to see a `tsconfig.json` with the mapper in it that exists only in memory.

We find the components and the code in a template ourselves, with a small scanner that follows Vue's own rules.

## Why

| | element-plus, 1,023 components |
|---|---|
| Calls and components that lead where Vue's released tools say | 99.99% of 7,883 |
| Files in which the scanner finds something else than Vue's compiler | 0 of 1,443, from four repositories |

- One server and one client for TypeScript, JavaScript and Vue.
- It is where Vue itself is heading.
- It needs nothing from the project, not even an installed `vue`, though without one it knows fewer types.

## Consequences

- The mapper is pinned, and `cargo xtask accuracy` compares it with the released tools. Update it only with that passing.
- The user needs Node.js, because the mapper runs in it. Everyone who works with Vue has it.
- The server runs the mapper only if we say that the workspace is trusted.
- Components in plain JavaScript work too, but code such as `this.$root.save()` has no types, so those wires are missing.

## Not chosen

- **Vue's released tools:** they agree with the mapper, and are the way back if it breaks. They need a second kind of
  server with a protocol of its own, for a compiler that is on its way out.
- **An HTML grammar for templates:** it stumbles over `{{ a < b }}` and loses the tags after it.
- **A community grammar for Vue:** there are several, and none is official.
