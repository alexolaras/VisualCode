use crate::{H128, Name, SymbolKey};

/// Short handle for a block: its place in the list of all blocks. Zero is the workspace itself.
///
/// Only good for one version of the map. What has to last refers to a [`SymbolKey`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct NodeId(pub u32);

impl NodeId {
    pub const WORKSPACE: NodeId = NodeId(0);

    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// A block on the map.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Node {
    pub key: SymbolKey,
    /// `None` only for the workspace.
    pub parent: Option<NodeId>,
    pub kind: NodeKind,
    /// What to call it on the map. The key may say more.
    pub name: Name,
    /// What the code says after the name, such as `(id: string): Promise<User>`. Empty if there is
    /// nothing to say, and for blocks that are not declarations.
    pub signature: Name,
    /// How many lines of code it stands for.
    pub lines: u32,
}

/// One vocabulary for every language.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum NodeKind {
    Workspace,
    Package,
    /// A folder, in languages where folders have no meaning of their own.
    Folder,
    /// A TypeScript file, a Rust or Python module, a C# namespace.
    Module,
    Type(TypeFlavor),
    Callable(CallFlavor),
    /// A struct field, enum variant or class property.
    Field,
    /// A constant, static or module-level variable.
    Value,
    Macro,
    /// Everything outside the workspace, one block per package.
    External,
    /// Some of the blocks in a container that would have too many otherwise.
    Group,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum TypeFlavor {
    Struct,
    Enum,
    Union,
    Trait,
    Class,
    Interface,
    Alias,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum CallFlavor {
    Function,
    Method,
}

/// Separate fingerprints for the parts of a declaration, so that a change can
/// be described as "signature changed", "body changed" or "docs only".
///
/// They cover the syntax tree rather than the text: reformatting does not
/// change them. Nested declarations are left out, since they are blocks of
/// their own.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct DeclHashes {
    /// Everything callers can see, except the name. Leaving the name out lets
    /// a rename be recognised.
    pub signature: H128,
    pub body: H128,
    pub doc: H128,
}

impl DeclHashes {
    pub const EMPTY: DeclHashes =
        DeclHashes { signature: H128::ZERO, body: H128::ZERO, doc: H128::ZERO };
}
