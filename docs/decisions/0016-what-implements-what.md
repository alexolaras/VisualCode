# 16. What implements what

Accepted, December 2026. Adds to [0015](0015-what-counts-as-a-reference.md). Changed in the same month: for TypeScript,
we no longer ask what implements a member.

## Why this needs deciding

A call through an interface leads to the interface. That is what the code says, and it is what the server answers. But
then a class that is only used through its interface looks unused, which is the normal case in C# with dependency
injection. In Jellyfin, `SessionManager` had 3 users. Those of `ISessionManager` did not show up anywhere near it.

## Decision

A member that implements or overrides another one has a reference to it. On the map, that is a wire from the class to the
interface or base class. It also counts for functions in objects, such as the `perform` in
`const save: Action = { perform() {} }`.

The window lists four things about a block:

| List | What is in it |
|---|---|
| Used by | Whoever names it |
| May be used by | Whoever uses something that it implements or overrides. Which implementation they end up in is only known when the program runs |
| Implemented by | The types and members behind it. A popular interface has so many that nobody would find its users among them |
| Uses | What it names, and what it implements or overrides |

Only the nearest link is kept. If `Coupon.apply` overrides `Discount.apply`, and that implements `Rule.apply`, then the
first has no wire to the last. The lists follow the whole chain. And if a class is in a list, its members are not in it
again.

## How we find out

| What | How |
|---|---|
| Members of classes in TypeScript | The server says where `extends` and `implements` lead. In exactly those types and the ones above them, we look for a member with the same name |
| Members of classes in C# | The server only knows the other direction. So we ask it what implements each member of a base type, and turn the answers around |
| Functions in objects | We ask for the definition of their name, as for any other reference. TypeScript leads to the property of the type that the object has to have |

The question for C# is an expensive one. So we only ask about members of types that a class is made from, directly or
not, and only if that class or one of its other base types has a member with the same name. We go by names for that. A
name too many costs a question, but never makes a wire.

| | Excalidraw | Jellyfin |
|---|---|---|
| Until all references are resolved | 15 s, as before | 94 s to 100 s, as before |
| Links that another tool knows, and we too | 194 of 195 | 1,578 of 1,585 |
| Functions and methods without anyone in the first three lists | 808, now 449 | 3,305, now 1,998 |

We asked TypeScript's server the same question at first. It says nothing about classes that are neither abstract nor an
interface, and it searches every loaded project again for each member: 43 s in nest. In five repositories, it knew 6
links that we now miss, and we know several hundred that it left out. The other tool knows 2,936 in TanStack Query, and
we have all of them. In nest, we have 684 of 722. The rest are interfaces that repeat a member of another one, and
`static` methods that it takes for those of an interface.

The other tools leave out functions in objects and C# properties, so most of our links cannot be checked that way. We
looked at 28 of those, and all were right.

## Consequences

- A TypeScript class has no link if it gets its base type in a roundabout way, such as
  `type Reader = Deserializer<Request>` or a function that returns a class.
- An `abstract` member of a C# class that stands in for one of an interface has no link either. What overrides it leads to
  both.
- A TypeScript class that has everything an interface asks for, but does not say `implements`, has no link.
- What implements an interface of a library still looks unused, for example `Dispose`, and so do tests, constructors and
  endpoints that a framework calls. The window says so if there is nobody in the first two lists.

## Not chosen

- **Matching members by name in C# too:** no questions at all, but overloads and generic types would make wrong wires.
  In TypeScript, all overloads of a method are one block.
- **Adding the users of the interface to "Used by":** shorter, but then the list would claim something that nobody can
  know from the code.
