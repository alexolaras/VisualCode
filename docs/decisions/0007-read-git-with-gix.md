# 7. Read Git with `gix`, change it with `git`

Accepted, December 2026. Not built yet.

## Decision

Status, diffs, blobs and history are read with the `gix` crate. Anything that changes a repository runs the user's own
`git` program.

## Why

`gix` can read everything the semantic diff needs, including renames, without starting a process for each question.
Its support for checking out and resetting is not finished. The `git` program also respects the user's hooks, filters
and credentials, which matters as soon as something is written.
