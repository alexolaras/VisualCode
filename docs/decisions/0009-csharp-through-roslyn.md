# 9. C# through Roslyn's own language server

Accepted, December 2026.

## Decision

`roslyn-language-server` says where C# references lead. It is Microsoft's server, the one behind C# in VS Code, and it
comes as a .NET tool under the MIT license.

## Why

| | Jellyfin, 280,000 lines |
|---|---|
| Calls that lead where a separate indexer says | 99.99% of 13,507 |
| All other references | 100% |
| Loaded after | 12 to 24 s |
| All 124,000 references resolved after another | 170 s |

The one missing call is a gap in the server: its tooltip names the right method, but asked for the definition it returns
nothing.

## What is special about it

| What it does | What we do |
|---|---|
| Says it is ready even if no project could be loaded, and then finds nothing | Watch its log for projects with problems, and pass the first one on as a warning |
| Runs `dotnet restore` in the user's repository when packages are missing | Switch that off. The missing packages show up as a warning |
| Leads to `using Rule = Shop.IPriceRule` and stops there | Follow the alias: `Joined::Alias` |
| Says nothing when it reloads a changed project | Open: the engine has to ask again after a change to a project file |

`Result` and `Result<T>` are two types in C#, so the number of type parameters is part of a type's key: ``Result`` and
``Result<>``. Parts of a partial class share one key and are one block.

## Consequences

- The user needs the .NET 10 runtime for the server, and the SDK that the repository asks for.
- Loading a project runs its build files. That is code from the repository, so the rule about trusted folders applies.
- Resolving is slower than in other languages. Much of the time goes into names from libraries, for which the server
  first writes a source file. A name that no declaration or alias in the repository has cannot lead inside. Not asking
  about those halved the lookups in a sample, took a third off the time and lost no wire. The engine should do that,
  because it knows all names.
- A use of an operator or indexer of our own types makes no wire yet, because it looks like any other sum or list access.
- Razor files (`.razor`, `.cshtml`) are not read.

## Not chosen

- **`csharp-ls` and OmniSharp:** built on the same compiler, by smaller teams.
- **Our own program on top of Roslyn:** would be faster, since it could resolve a whole file at once. It is the way to go
  if 170 seconds turn out to be too long in practice.
