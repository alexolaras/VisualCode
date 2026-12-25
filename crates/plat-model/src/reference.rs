/// What a piece of code does with the thing it mentions.
///
/// The syntax tree decides this. A language server only says where the target
/// is, not how it is used.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum RefKind {
    Import,
    Call,
    Instantiate,
    /// A component used as a JSX element.
    Render,
    TypeUse,
    Implements,
    Extends,
    /// A member takes the place of one in a type that its own type is made from.
    Override,
    /// Its value is used. For a function, that means it is passed on without being called.
    Read,
    Write,
    Macro,
    Decorate,
}

/// Why a reference has no known target.
///
/// "The server said there is no definition" and "the server failed to answer"
/// are different facts, and mixing them up makes wires vanish silently.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Why {
    /// Not asked yet.
    Pending,
    /// No language server may run here, for example in an untrusted workspace.
    NotAnalyzed,
    /// The server gave up, crashed or timed out. Worth asking again.
    ServerError,
    /// The server answered, and it knows no definition.
    Unknown,
}
