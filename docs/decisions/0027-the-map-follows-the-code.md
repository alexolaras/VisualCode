# 27. The map follows the code

Accepted, January 2027. Adds to [0013](0013-what-is-saved-about-a-folder.md).

## Why this needs deciding

Until now, a map showed what the code was when someone had opened the folder or clicked on **Refresh**. People who watch
a program change their code, or who write some themselves, should see it on the map at once. That also is what comparing
two versions of the code will build on.

Most of a change is easy to follow. What is hard is to know where references lead now, because a change in one file can
reach any other one through any number of steps. 0013 says why a mistake there is worse than waiting. So there has to be
a quick answer and a certain one.

## Decision

After something in the folder has changed, there are four steps, and the map shows the result of each:

| | What happens | What is right then |
|---|---|---|
| 1 | Files that have changed are read again | All blocks. Wires stay where the code around them is the same |
| 2 | The language server looks up the references in those files | What they use |
| 3 | The same for files that use something that has changed, or a name that is new | Nearly everything |
| 4 | Once nobody has changed anything for a while, the server looks up all references again | Everything |

- **The server keeps running in between**, and is told which files are new, different or gone. It starts with the first
  change, and ends after ten minutes without any. Opening a folder in which nothing has changed still starts none.
- **Step 4 is the same search as for a new map**, only with a server that runs already. So whatever the first three
  steps get wrong does not last, and there are no rules about what can depend on what that could have a mistake in them.
- **Step 4 waits for at least five seconds without a change, and for twice as long as it took the last time.** In a
  large repository it keeps several processor cores busy for half a minute.
- **A new change ends the work on the one before.** Only the very first search for wires goes on, because old wires are
  better than none. What has changed meanwhile comes after that.
- **Changes in formatting and comments need no server.** A file has a fingerprint of everything that a compiler reads.
  If that is the same, each reference leads where it did. Comments with types count, as in `/** @type {Order} */`.
- **Changes that follow each other within 75 milliseconds are one**, but nobody waits longer than 300. While Git changes
  the folder, the map waits until it is done.
- **Any change makes us look at the whole folder**, and read again what has another time or size. What the system says
  about single files is only used to tell whether something may have changed at all. So it does not matter if it leaves
  out some of it, and a folder with another name is nothing special.
- **Nothing moves, and nothing flickers.** Blocks keep their places as in 0013. Whoever looks at a block goes on looking
  at it, also in the middle of a flight to it, and if it is gone, at the place where it was. The window keeps what it
  has drawn of all scopes that look the same.
- **Folders that the user does not trust get step 1**, which runs nothing from there.

**Refresh** stays. It reads everything and starts new servers, for changes that nobody has noticed, such as in files
that Git ignores.

## The same as a new map

Two tests check that a map which has followed any changes is like a new one. One changes a few small files at random and
uses names in place of a server. The other is `cargo xtask live`: it changes files of a real repository while a map of
it is open, the way people and programs do. It renames and deletes functions, cuts out lines so that the code does not
parse, and adds, removes and restores files. Then it compares the map with a new one, block by block and reference by
reference.

On an Apple M3, with 15 single changes in each repository and then 25 in a row:

| | excalidraw | NestJS | TanStack Query | element-plus (Vue) |
|---|---|---|---|---|
| Blocks are right, after a file is saved | 0.19 s | 0.21 s | 0.23 s | 0.22 s |
| The wires of that file are right | 0.29 s | 0.29 s | 0.33 s | 0.49 s |
| The wires of files that use it are right | 0.40 s | 0.31 s | 0.33 s | 0.52 s |
| References that were wrong until step 4, worst of four times | none of 120,000 | none of 98,000 | 34 of 92,000 | 33 of 60,000 |
| References that differ from a new map after step 4 | 0 or 1 | 0 | 0 to 4 | 0 |

These are the middle cases. The first 0.075 seconds are the wait for more changes. If a file is gone that many tests
use, it can take two seconds until the wires of all of them are right. And once, a change in NestJS left 4,000
references wrong until step 4: the file was gone that leads to everything in a package, and nothing shows which others
depend on that.

The few that differ at the end are not because of the updates. TypeScript does not always give the same answer: where it
has to work out types in a circle, as in some chains of `.then(…).catch(…)`, two new servers that are asked the same
questions can disagree, and they do in exactly these places. So the command allows for one difference in 10,000 and
shows it.

## Consequences

- The window does not ask for maps any more. It gets each new one, with a number, and names that number when it asks
  something about a block. Otherwise it could get an answer about another block that has the same id in the next map.
- While a server runs, it takes as much memory as in an editor: 1.3 GB in excalidraw.
- C#'s server loads its projects once. For files that have changed, it gets the new text. For new and deleted ones, it
  has to start again, which takes as long as loading the projects.
- Code that no `tsconfig.json` covers can use other files without importing them. So the server has all such files open
  when it is asked about one.
- On Linux, watching a large folder can need more watches than the system allows. Then the window says that changes only
  show after a refresh.

## Not chosen

- **Work out which files a change can reach**, instead of step 4. TypeScript's compiler does that for itself when it
  watches files, but its server does not tell. We would have to follow all imports by ourselves, and be right about
  every alias in every configuration. Something for later, if step 4 turns out to be too slow.
- **Parse only the part of a file that has changed.** Parsing all of it takes at most 30 milliseconds for the largest
  one in excalidraw.
- **Send only the scopes that have changed to the window.** All of them together take less than a millisecond to pack.
