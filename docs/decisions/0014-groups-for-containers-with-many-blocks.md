# 14. Groups for containers with many blocks

Accepted, December 2026. Adds to [0011](0011-what-a-typescript-map-is-made-of.md) and
[0012](0012-what-a-csharp-map-is-made-of.md).

## Decision

When a container with more than 60 blocks comes onto the map, its contents are put into groups. A group is a block that
only exists on the map. It holds blocks of one kind that belong together by name:

- **Names that begin with the same words:** `get… methods`, `Excalidraw… types`. At least five of them.
- **A stretch of the alphabet** for the names that are left: `A–F files`. The cuts are where a few letters tell the
  neighbours apart, as in a phone book, so it can also be `GetF–GetP methods`. If no more than 40 are left, they stay
  together as `Other files`.
- **All of a kind,** if there are at most 40: `Fields and properties`.

Kinds with fewer than five blocks stay outside. `getUrl`, `GET_URL` and `GetURL` count as the same words.

A group is a rule, and that rule is its key, for example `functions:get*`. So it is saved like any other block, and the
groups of a container never change by themselves:

| What happens | What the map does |
|---|---|
| A block is new | It joins the group that it fits, or stays outside if there is none. Nothing else moves |
| A group becomes empty | It disappears. If one of its blocks returns within 90 days, the group does too, in its old place |
| A container without groups grows beyond 60 blocks, or a group does | Nothing, but the window offers to tidy up |
| A container with groups shrinks to 30 blocks or fewer | The same |

Only tidying up makes new groups for a container that was on the map already. It can be undone.

## Why

- Nobody can take in 278 blocks at once, and their wires cross so often that they tell nothing. The table shows what
  groups change.
- Names and kinds rarely change. Groups that follow the wires (community detection) fit the code better at first, but
  shift whenever someone adds a call.
- Without saved rules, one more block could push a container over the limit, or a family of names, and everything in it
  would move.

| | Excalidraw | Jellyfin |
|---|---|---|
| Containers with more than 60 blocks | 12, now none | 16, now none |
| Most blocks in one scope | 278, now 60 | 227, now 60 |
| Groups | 79 | 100 |
| Wires | 7,166, now 5,815 | 8,040, now 7,364 |
| Places where wires cross | 27,255, now 5,800 | 6,942, now 3,889 |

## Consequences

- Finding a block takes one more step. Its group is in the path that the window shows for a selected block.
- A wire between two groups stands for all references between their contents. Which method calls which one in another
  group is not visible yet. That needs a list of callers and callees.
- Names that are all the same cannot be told apart, so a test file with 82 functions called `data` gets a group of 82.
- Maps that were saved before there were groups stay as they are until someone tidies them up.
- How a rule is written in a key must never change, or saved groups would be lost.
