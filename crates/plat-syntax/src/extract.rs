use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use plat_model::{
    CallFlavor, DeclHashes, DescKind, Descriptor, H128, Hasher128, LangId, Name, NodeKind, RefKind,
    Span, TypeFlavor,
};
use tree_sitter::{Node, Parser, QueryCursor, StreamingIterator as _, Tree};

use crate::Grammar;
use crate::grammar::{Capture, Syntax};
use crate::hashing::{DeclHasher, feed_tree};
use crate::locals::Locals;
use crate::signature::signature;
use crate::surroundings::Surroundings;
use crate::vue::extract_component;

/// Where a declaration is in its file. Those that have the same path, such as the overloads of a
/// function, are told apart by how many others come before them.
pub type NumberedPath = (Vec<Descriptor>, usize);

/// Everything the syntax tree says about one file.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FileFacts {
    /// In source order, parents before their children.
    pub decls: Vec<Decl>,
    /// In source order.
    pub sites: Vec<Site>,
    pub aliases: Vec<Alias>,
    /// What TypeScript code imports from, such as `./cart` or `react`. In source order.
    pub modules: Vec<Span>,
    /// The file does not parse cleanly. The facts cover the parts that do.
    pub has_errors: bool,
    /// Stays the same as long as only the formatting changes, or comments for people.
    pub code: H128,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Decl {
    pub kind: NodeKind,
    pub name: Name,
    /// How many type parameters belong to the name. In C#, `Result` and `Result<T>` are two
    /// different types. Zero in languages that do not allow this.
    pub arity: u32,
    /// What it says about itself after its name, such as `(id: string): Promise<User>`.
    pub signature: Name,
    /// Whether another declaration may be the rest of it, as C#'s `partial` says.
    pub is_partial: bool,
    /// Index of the enclosing declaration.
    pub parent: Option<u32>,
    /// Set for members of a Rust `impl` block, which belong to a type that may
    /// be declared somewhere else.
    pub impl_header: Option<ImplHeader>,
    /// The whole declaration, with its modifiers, attributes and doc comments.
    pub extent: Span,
    pub name_span: Span,
    pub hashes: DeclHashes,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ImplHeader {
    pub type_name: Name,
    /// Includes generic arguments, because `From<A>` and `From<B>` are different impls.
    pub trait_name: Option<Name>,
}

/// A token that refers to something, at the exact place to ask a language server about.
///
/// The name of a member is one too, because it can stand in for a member of a base type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Site {
    pub kind: RefKind,
    pub span: Span,
    /// Index of the declaration that contains it. `None` at file level.
    pub owner: Option<u32>,
}

/// A name that only stands for something else, as in C#'s `using Rule = Shop.IPriceRule` or in an
/// import.
///
/// The C# server leads to the alias and stops there. TypeScript's sometimes does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Alias {
    pub name: Span,
    /// Index of the site that refers to the real thing.
    pub site: u32,
}

impl Site {
    /// Whether the code mentions something here. The name of a member only does that in a way, and
    /// most of them stand for nothing but themselves.
    pub fn is_mention(&self) -> bool {
        self.kind != RefKind::Override
    }
}

impl Decl {
    /// Whether it says more than what its users can see. An overload in TypeScript does not.
    pub fn has_body(&self) -> bool {
        self.hashes.body != H128::of(&[])
    }
}

impl FileFacts {
    /// The smallest declaration whose extent contains `offset`.
    pub fn enclosing(&self, offset: u32) -> Option<u32> {
        // The last declaration to start before the offset either contains it or
        // is nested in the one that does.
        let after = self.decls.partition_point(|decl| decl.extent.start <= offset);
        let mut candidate = after.checked_sub(1).map(|index| index as u32);
        while let Some(index) = candidate {
            let decl = &self.decls[index as usize];
            if decl.extent.contains(offset) {
                break;
            }
            candidate = decl.parent;
        }
        candidate
    }

    /// Whether a declaration is another one or around it. `None` stands for the file.
    pub fn is_around(&self, outer: Option<u32>, inner: Option<u32>) -> bool {
        let outwards = |&decl: &u32| self.decls[decl as usize].parent;
        outer.is_none() || std::iter::successors(inner, outwards).any(|decl| Some(decl) == outer)
    }

    /// What an import is from, such as `./cart` or `react`. `None` if that is not how imports work
    /// in the language.
    pub fn module_of(&self, import: &Site, text: &str) -> Option<Span> {
        // In `import('./cart')`, it is all there is.
        let before = text[..import.span.start as usize].chars().next_back();
        if matches!(before, Some('"' | '\'' | '`')) {
            return Some(import.span);
        }
        // Every other import names it at the end.
        let after = self.modules.partition_point(|module| module.start < import.span.end);
        self.modules.get(after).copied()
    }

    /// The path of each declaration, see [`FileFacts::local_path`].
    pub fn numbered_paths(&self) -> Vec<NumberedPath> {
        let mut counts: HashMap<Vec<Descriptor>, usize> = HashMap::new();
        let number = |decl| {
            let path = self.local_path(decl);
            let count = counts.entry(path.clone()).or_default();
            *count += 1;
            (path, *count - 1)
        };
        (0..self.decls.len() as u32).map(number).collect()
    }

    /// The part of a declaration's symbol key that this file alone determines.
    pub fn local_path(&self, index: u32) -> Vec<Descriptor> {
        let decl = &self.decls[index as usize];
        let mut path = decl.parent.map(|parent| self.local_path(parent)).unwrap_or_default();
        if let Some(header) = &decl.impl_header {
            path.push(Descriptor { kind: DescKind::Type, name: header.type_name.clone() });
            if let Some(name) = &header.trait_name {
                path.push(Descriptor { kind: DescKind::ImplOf, name: name.clone() });
            }
        }
        // In C# and TypeScript, `namespace A.B` is short for one inside the other.
        if decl.kind == NodeKind::Module && decl.name.split('.').all(is_identifier) {
            let modules = decl.name.split('.').map(Name::from);
            path.extend(modules.map(|name| Descriptor { kind: DescKind::Module, name }));
            return path;
        }
        let kind = match decl.kind {
            NodeKind::Type(_) => DescKind::Type,
            NodeKind::Callable(_) => DescKind::Callable,
            NodeKind::Field => DescKind::Field,
            NodeKind::Value => DescKind::Value,
            NodeKind::Macro => DescKind::Macro,
            NodeKind::Workspace
            | NodeKind::Package
            | NodeKind::Folder
            | NodeKind::Module
            | NodeKind::External
            | NodeKind::Group => DescKind::Module,
        };
        let name = match decl.arity {
            0 => decl.name.clone(),
            // As in C#: `Result<>`, `Dictionary<,>`.
            arity => format!("{}<{}>", decl.name, ",".repeat(arity as usize - 1)).into(),
        };
        path.push(Descriptor { kind, name });
        path
    }
}

/// Parses a file and collects its declarations and reference sites.
pub fn extract(grammar: Grammar, text: &str) -> FileFacts {
    let Some(syntax) = grammar.syntax() else {
        return extract_component(text);
    };
    let tree = parse(syntax, text);
    let root = tree.root_node();

    let captured = Captured::collect(syntax, root, text);
    let surroundings = Surroundings::new(text, captured.decls.values().map(|raw| raw.node));
    let (decls, nodes) = captured.nest(text, &surroundings);
    let mut facts = FileFacts { decls, has_errors: root.has_error(), ..FileFacts::default() };

    let hasher = DeclHasher::new(text, &surroundings, nodes.iter().flatten().map(|it| it.0));
    for (decl, node) in facts.decls.iter_mut().zip(&nodes) {
        decl.hashes = match node {
            Some((node, name)) => hasher.hash(*node, *name, decl.kind),
            None => hasher.hash_statements(&captured.statements),
        };
    }
    facts.sites = captured.sites(&facts, text);
    if matches!(grammar.lang(), LangId::TypeScript | LangId::CSharp) {
        let names = nodes.iter().map(|node| node.map(|(_, name)| name));
        facts.sites.extend(overrides(&facts.decls, names));
        facts.sites.sort_unstable_by_key(|site| (site.span, site.kind));
    }
    facts.aliases = captured.aliases(&facts.sites);
    facts.modules = captured.modules.iter().map(|&module| span(module)).collect();
    facts.modules.sort_unstable();
    let mut code = Hasher128::default();
    feed_tree(root, text, &mut code);
    facts.code = code.finish();
    facts
}

pub(crate) fn parse(syntax: &Syntax, text: &str) -> Tree {
    let mut parser = Parser::new();
    parser
        .set_language(&syntax.language)
        .expect("the lockfile pins grammars that match tree-sitter");
    parser.parse(text, None).expect("parsing only fails without a language or when cancelled")
}

/// Query results, before they are put in order.
#[derive(Default)]
struct Captured<'tree> {
    decls: HashMap<usize, RawDecl<'tree>>,
    impls: Vec<(Node<'tree>, ImplHeader)>,
    /// By node. `None` means the token must be ignored.
    refs: HashMap<usize, (usize, Node<'tree>, Option<RefKind>)>,
    /// Calls inside macro arguments, which the grammar leaves as loose tokens.
    macro_calls: Vec<Node<'tree>>,
    /// The new name and what it stands for.
    aliases: Vec<(Node<'tree>, Node<'tree>)>,
    /// What imports are from.
    modules: Vec<Node<'tree>>,
    /// Where variables and parameters get their names.
    locals: Vec<Node<'tree>>,
    /// The statements of a C# file that are outside of any type.
    statements: Vec<Node<'tree>>,
}

/// What the C# compiler calls the class it makes of such statements.
const TOP_LEVEL: &str = "Program";

#[derive(Clone, Copy)]
struct RawDecl<'tree> {
    pattern: usize,
    node: Node<'tree>,
    name: Node<'tree>,
    kind: NodeKind,
    /// Drop it if it turns out to be inside a function.
    only_outside_functions: bool,
}

pub(crate) const FUNCTION: NodeKind = NodeKind::Callable(CallFlavor::Function);

impl<'tree> Captured<'tree> {
    fn collect(syntax: &Syntax, root: Node<'tree>, text: &str) -> Self {
        let mut found = Captured::default();
        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(&syntax.query, root, text.as_bytes());
        while let Some(found_match) = matches.next() {
            let pattern = found_match.pattern_index;
            let (mut name, mut decl, mut scope, mut impl_type, mut impl_trait) =
                (None, None, None, None, None);
            let (mut alias, mut reference) = (None, None);
            for capture in found_match.captures() {
                let node = capture.node;
                match syntax.capture(capture.index) {
                    Capture::Name => name = Some(node),
                    Capture::Decl(kind) => decl = Some((node, kind, false)),
                    Capture::Member => decl = Some((node, FUNCTION, true)),
                    Capture::ImplScope => scope = Some(node),
                    Capture::ImplType => impl_type = Some(node),
                    Capture::ImplTrait => impl_trait = Some(node),
                    Capture::Ref(kind) => {
                        reference = Some(node);
                        found.add_ref(pattern, node, Some(kind));
                    }
                    Capture::Alias => alias = Some(node),
                    Capture::Module => found.modules.push(node),
                    Capture::Unused => {}
                    Capture::Local => found.locals.push(node),
                    Capture::Ignore => found.add_ref(pattern, node, None),
                    Capture::MacroTokens => collect_macro_calls(node, &mut found.macro_calls),
                }
            }
            if let (Some((node, kind, only_outside_functions)), Some(name)) = (decl, name) {
                let raw = RawDecl { pattern, node, name, kind, only_outside_functions };
                let known = found.decls.entry(node.id()).or_insert(raw);
                if raw.pattern < known.pattern {
                    *known = raw;
                }
            }
            found.aliases.extend(alias.zip(reference));
            if let (Some(scope), Some(impl_type)) = (scope, impl_type) {
                let header = ImplHeader {
                    type_name: type_name(impl_type, text),
                    trait_name: impl_trait.map(|node| trait_name(node, text)),
                };
                found.impls.push((scope, header));
            }
        }
        // They come before all types. If not, the file is broken, and we take what comes first.
        found.statements = root
            .children(&mut root.walk())
            .take_while(|child| !found.decls.contains_key(&child.id()))
            .filter(|child| child.kind() == "global_statement")
            .collect();
        found
    }

    fn add_ref(&mut self, pattern: usize, node: Node<'tree>, kind: Option<RefKind>) {
        let known = self.refs.entry(node.id()).or_insert((pattern, node, kind));
        if pattern < known.0 {
            *known = (pattern, node, kind);
        }
    }

    /// Orders declarations and finds their parents. Also returns the syntax
    /// nodes of each declaration and its name, or `None` for the class that top-level statements
    /// are in. Hashes are filled in later.
    fn nest(
        &self,
        text: &str,
        surroundings: &Surroundings<'tree>,
    ) -> (Vec<Decl>, Vec<Option<(Node<'tree>, Node<'tree>)>>) {
        enum Item<'a, 'tree> {
            Decl(&'a RawDecl<'tree>),
            Impl(&'a ImplHeader),
            TopLevel,
        }
        #[derive(Clone, Copy)]
        enum Scope<'a> {
            Decl(u32, NodeKind),
            Impl(&'a ImplHeader),
        }

        let mut items: Vec<_> = self
            .decls
            .values()
            .map(|raw| (surroundings.extent(raw.node), raw.pattern, Item::Decl(raw)))
            .chain(self.impls.iter().map(|(node, header)| (span(*node), 0, Item::Impl(header))))
            .collect();
        if let [first, .., last] | [first @ last] = &self.statements[..] {
            let all = Span::new(span(*first).start, span(*last).end);
            items.push((all, 0, Item::TopLevel));
        }
        // They come out of a hash map, so the order has to be settled completely.
        items.sort_unstable_by_key(|(span, pattern, item)| {
            let name = if let Item::Decl(raw) = item { raw.name.start_byte() } else { 0 };
            (span.start, Reverse(span.end), *pattern, name)
        });

        let mut decls: Vec<Decl> = Vec::with_capacity(self.decls.len());
        let mut nodes = Vec::with_capacity(self.decls.len());
        // What we are inside of, outermost first, and where each ends.
        let mut scopes: Vec<(u32, Scope)> = Vec::new();
        for (extent, _, item) in items {
            while scopes.last().is_some_and(|&(end, _)| end <= extent.start) {
                scopes.pop();
            }
            let raw = match item {
                Item::Decl(raw) => raw,
                Item::Impl(header) => {
                    scopes.push((extent.end, Scope::Impl(header)));
                    continue;
                }
                Item::TopLevel => {
                    let kind = NodeKind::Type(TypeFlavor::Class);
                    scopes.push((extent.end, Scope::Decl(decls.len() as u32, kind)));
                    decls.push(Decl {
                        kind,
                        name: TOP_LEVEL.into(),
                        arity: 0,
                        signature: Name::default(),
                        // It can have more members in `partial class Program`.
                        is_partial: true,
                        parent: None,
                        impl_header: None,
                        extent,
                        name_span: Span::new(extent.start, extent.start),
                        hashes: DeclHashes::EMPTY,
                    });
                    nodes.push(None);
                    continue;
                }
            };
            let in_function = || {
                scopes
                    .iter()
                    .any(|(_, scope)| matches!(scope, Scope::Decl(_, NodeKind::Callable(_))))
            };
            let name = decl_name(raw.name, text);
            if name == "_" || raw.only_outside_functions && in_function() {
                continue;
            }
            let container = scopes.last().map(|&(_, scope)| scope);
            let kind = match (raw.kind, container) {
                (FUNCTION, Some(Scope::Impl(_) | Scope::Decl(_, NodeKind::Type(_)))) => {
                    NodeKind::Callable(CallFlavor::Method)
                }
                (kind, _) => kind,
            };
            let parent = scopes.iter().rev().find_map(|&(_, scope)| match scope {
                Scope::Decl(index, _) => Some(index),
                Scope::Impl(_) => None,
            });
            let impl_header = match container {
                Some(Scope::Impl(header)) => Some(header.clone()),
                _ => None,
            };
            let index = decls.len() as u32;
            let signature = signature(text, raw.node, raw.name, kind);
            decls.push(Decl {
                kind,
                name,
                signature,
                arity: if matches!(kind, NodeKind::Type(_)) { arity(raw.node) } else { 0 },
                is_partial: is_partial(raw.node, text),
                parent,
                impl_header,
                extent,
                name_span: span(raw.name),
                hashes: DeclHashes::EMPTY,
            });
            nodes.push(Some((raw.node, raw.name)));
            scopes.push((extent.end, Scope::Decl(index, kind)));
        }
        (decls, nodes)
    }

    fn sites(&self, facts: &FileFacts, text: &str) -> Vec<Site> {
        let names: HashSet<Span> = facts.decls.iter().map(|decl| decl.name_span).collect();
        let mut locals = Locals::default();
        self.locals.iter().for_each(|&name| locals.add(name, true, text));
        self.decls.values().for_each(|decl| locals.add(decl.name, false, text));
        let captured = self.refs.values().filter_map(|&(_, node, kind)| Some((node, kind?)));
        let captured = captured.filter_map(|(node, kind)| {
            let kind = match node.kind() {
                _ if !locals.covers(node, text) => kind,
                // `{ size }` with a local variable still sets the `size` of the object.
                "shorthand_property_identifier" => RefKind::Write,
                _ => return None,
            };
            Some((span(node), kind))
        });
        let in_macros = self.macro_calls.iter().map(|&node| (span(node), RefKind::Call));
        let mut sites: Vec<_> = captured
            .chain(in_macros)
            .filter(|(span, _)| !names.contains(span))
            .map(|(span, kind)| Site { kind, span, owner: facts.enclosing(span.start) })
            .collect();
        sites.sort_unstable_by_key(|site| (site.span, site.kind));
        sites
    }

    fn aliases(&self, sites: &[Site]) -> Vec<Alias> {
        let site_of = |node| sites.binary_search_by_key(&span(node), |site| site.span).ok();
        let aliases = self.aliases.iter();
        aliases
            .filter_map(|&(name, of)| Some(Alias { name: span(name), site: site_of(of)? as u32 }))
            .collect()
    }
}

/// The names of all members that could implement or override something.
///
/// Those are the members of types, and functions in objects, as in `register({ run() {} })`.
fn overrides<'tree>(decls: &[Decl], names: impl Iterator<Item = Option<Node<'tree>>>) -> Vec<Site> {
    let is_member = |decl: &Decl, name: Option<Node>| match decl.parent {
        Some(parent) if matches!(decls[parent as usize].kind, NodeKind::Type(_)) => {
            decls[parent as usize].kind != NodeKind::Type(TypeFlavor::Enum)
                && matches!(decl.kind, NodeKind::Callable(_) | NodeKind::Field)
        }
        _ => {
            let is_key = |name: Node| matches!(name.kind(), "property_identifier" | "string");
            matches!(decl.kind, NodeKind::Callable(_)) && name.is_some_and(is_key)
        }
    };
    let members = decls.iter().zip(names).enumerate();
    // Every class in JavaScript has its own.
    let members = members.filter(|(_, (decl, _))| decl.name != "constructor");
    let members = members.filter(|&(_, (decl, name))| is_member(decl, name));
    let site = |(index, (decl, _)): (usize, (&Decl, _))| Site {
        kind: RefKind::Override,
        span: decl.name_span,
        owner: Some(index as u32),
    };
    members.map(site).collect()
}

/// Inside macro arguments, a name directly followed by `(...)` is probably a
/// call. The language server rejects the ones that are not.
fn collect_macro_calls<'tree>(tokens: Node<'tree>, out: &mut Vec<Node<'tree>>) {
    let mut cursor = tokens.walk();
    let mut previous: Option<Node> = None;
    for token in tokens.children(&mut cursor) {
        if token.kind() == "token_tree"
            && token.child(0).is_some_and(|open| open.kind() == "(")
            && let Some(name) = previous.filter(|node| node.kind() == "identifier")
        {
            out.push(name);
        }
        if token.kind() == "token_tree" {
            collect_macro_calls(token, out);
        }
        previous = Some(token);
    }
}

pub(crate) fn span(node: Node) -> Span {
    Span::new(node.start_byte() as u32, node.end_byte() as u32)
}

/// The name without quotes, for members written as `"name": ...`.
fn decl_name(node: Node, text: &str) -> Name {
    let name = span(node).of(text);
    if node.kind() == "string" { name.trim_matches(['"', '\'']).into() } else { compact(name) }
}

/// The number of type parameters, in the one grammar where they tell types apart: C#.
fn arity(node: Node) -> u32 {
    let mut cursor = node.walk();
    let list = node.children(&mut cursor).find(|child| child.kind() == "type_parameter_list");
    list.map_or(0, |list| list.named_child_count() as u32)
}

/// Whether it has the C# modifier that allows for more parts.
fn is_partial(node: Node, text: &str) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .any(|child| child.kind() == "modifier" && span(child).of(text) == "partial")
}

/// The type an `impl` block is about, without its generic arguments.
fn type_name(node: Node, text: &str) -> Name {
    let inner = match node.kind() {
        "generic_type" | "reference_type" | "pointer_type" => node.child_by_field_name("type"),
        "scoped_type_identifier" => node.child_by_field_name("name"),
        "dynamic_type" => node.child_by_field_name("trait"),
        _ => None,
    };
    inner.map_or_else(|| compact(span(node).of(text)), |inner| type_name(inner, text))
}

fn trait_name(node: Node, text: &str) -> Name {
    let mut name = type_name(node, text).to_string();
    if let Some(arguments) = node.child_by_field_name("type_arguments") {
        name.push_str(&compact(span(arguments).of(text)));
    }
    name.into()
}

/// Drops the whitespace that formatting may add or remove.
fn compact(text: &str) -> Name {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if out.ends_with(is_word_char) && word.starts_with(is_word_char) {
            out.push(' ');
        }
        out.push_str(word);
    }
    out.into()
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_identifier(name: &str) -> bool {
    !name.is_empty() && name.chars().all(is_word_char)
}
