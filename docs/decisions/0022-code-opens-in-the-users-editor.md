# 22. Code opens in the user's own editor

Accepted, December 2026. Adds to [0021](0021-blocks-show-their-code.md).

## Why this needs deciding

The map shows code, but nobody can change it there, and it is not meant to become an editor. People have one already.
From any block, it should take one click to get to the same place in theirs.

## Decision

- **The side panel says in which file and line a block is**, and a click on that opens it. A C# class in several files
  has one entry for each of them, with the main one first.
- **"Open in Rider" is a button next to "Read the code"**, with the name of the editor on it. Ctrl+E, or ⌘E on a Mac,
  does the same. The cursor ends up on the name of the block, so that the editor's own commands work there at once.
- **A click on the number of a line of code opens that line.**
- **We look for editors instead of asking for one.** If there are several, the panel offers all of them. The one that was
  used last for a language comes first the next time, because many people write C# in one editor and TypeScript in
  another. Until then, that is Rider for C# and Visual Studio Code for everything else.
- **The editor also opens the project**, and not only the file. Otherwise it could show the file in the window of some
  other project, where nothing can be looked up.
- **Only files on the map can be opened**, whatever the window asks for.

## How

Each editor gets the place on its command line. There are two ways to say it:

| | |
|---|---|
| Visual Studio Code and its relatives | `<folder> --goto <file>:<line>:<column>`, all counted from 1 |
| JetBrains | `<folder> --line <line> --column <column> <file>`, with columns counted from 0 |

If the folder is open already, both show the file in that window. Rider wants a solution instead of a folder. It gets the
one in the closest folder around the file. If there are several, it gets that folder and asks which one to open.

On macOS, the editors are apps in one of the two `Applications` folders, and `open -na` starts them. On Windows, we look
for their programs where installers put them, and on Linux for their commands in `PATH`. The last choice is kept in
`editors.json`, next to the list of trusted folders.

## What it costs

- The place is the one from when the map was made. If someone has added lines above it since, the editor opens a few
  lines off. Refresh corrects that, and live updates will later do it by themselves.
- Someone who has only a part of the folder open in their editor, or a folder around it, gets another window.
- We have tried Visual Studio Code and Rider on macOS. The others are started the same way as one of these two.

## Not chosen

- **Links such as `vscode://file/…`.** Visual Studio Code asks for permission first, and it does not open the folder.
- **The program that the system has for a kind of file.** It gets no line, and for `.ts` it is often a video player.
- **A setting with a command to run.** It would work with every editor, but everyone would have to find out the right one
  first. It can still come for editors that are not on the list.
- **Visual Studio, for now.** Its command line can open a file in a window that is open already, but its documentation
  does not say how to go to a line there. Finding out takes a Windows computer.
