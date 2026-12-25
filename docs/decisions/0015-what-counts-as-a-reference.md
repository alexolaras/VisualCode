# 15. What counts as a reference

Accepted, December 2026. Adds to [0001](0001-language-servers-decide-where-wires-lead.md) and
[0011](0011-what-a-typescript-map-is-made-of.md).

## Why this needs deciding

The first maps had calls, imports, types and writes. They left out constants that are only read, and functions that are
passed on without being called, as in `onClick={save}`. So a block could look unused although it was not.

But most names in code stand for a local variable or a parameter. Those have no block. Asking a language server about
every one of them takes time, and the answers would only add noise.

## Decision

Every name counts that leads to a block, whatever the code does with it:

| | Examples |
|---|---|
| Read | `TAX`, `order.total`, `const { total } = order`, `onClick={save}` |
| Write | `order.total = 1`, `{ total: 1 }`, `<Order total={1} />`, `new Order { Total = 1 }` |
| Type use | also `typeof config`, `Order["total"]`, and the class in `register(Order)` |

These do not count:

- **Local variables and parameters.** In JavaScript and TypeScript, we find them ourselves. The innermost code around a
  name that introduces it decides, so this takes no compiler. In C#, their names rarely match one that has a block, and
  the server is not asked about names without one ([0012](0012-what-a-csharp-map-is-made-of.md)).
- **Names in the code around them.** A method that mentions the `T` of its class does not use the class.
- **The options of a call.** In `open({ path })`, the function gets one call, and not also a write to `path`. If the
  options have a type with a block, their properties do count.
- **Exports of the file itself.** To export something is not to use it.
- **A block, if the next name leads into it.** `Order.create()` is one reference to `create`, and `COLORS.red` is one to
  `COLORS`. The lists of `Order` have it all the same, because they include everything inside.

A name that a module imports, or takes out of an object, stands for the original. After `const { rows } = useRows()`,
whoever reads `rows` uses `useRows`.

## What it costs

Before and after, in the test repositories:

| | Excalidraw | element-plus | Jellyfin | Kavita |
|---|---|---|---|---|
| References between blocks | 58,363, now 118,940 | 31,142, now 59,770 | 42,019, now 73,798 | 60,400, now 108,990 |
| Wires they become, without groups | 7,166, now 10,348 | 4,371, now 9,737 | 8,039, now 14,074 | 7,235, now 11,601 |
| Until all are resolved | 11.5 s, now 14.9 s | 9.0 s, now 12.7 s | 84 s, now 101 s | 82 s, now 99 s |
| Reads that lead where another tool says | 99.99% of 48,754 | 99.99% of 14,352 | 99.99% of 38,253 | 99.97% of 58,040 |

Without looking for local names ourselves, there would be 178,033 reads to ask about in excalidraw instead of 82,120.
We compared these names with the index of another TypeScript compiler, and found none that was wrongly left out.

## Consequences

- Of 8,684 properties, fields and enum members in Jellyfin, 1,364 have no users. Before, only those that something
  writes had any.
- A block without users can still be in use. Calls through an interface lead to the interface, and not to what
  implements it. Of 7,318 methods in Jellyfin, 3,305 have no users. Those we looked at were mostly implementations,
  tests, and constructors and endpoints that a framework calls. [0016](0016-what-implements-what.md) deals with the
  first kind.
- Wires cross more often: 10,055 times in excalidraw instead of 5,800, and 14,408 times in Jellyfin instead of 3,889.
  Drawing them stays as fast as before.
- If an object can have one of several types, the server may choose another one of them than other tools do. That is so
  for 1% of the writes in excalidraw.
- Attributes in Vue templates (`:total="1"`) do not count as writes yet. Neither do names in square brackets
  (`order["total"]`), except in types.
- Rust and Python have no reads yet. They are not on the map either.

## Not chosen

- **Asking the server about local names too:** the same wires, but twice the questions in TypeScript.
- **Only reads of whole variables, without properties:** fewer wires, but then no property could show who uses it.
