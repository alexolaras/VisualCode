//! Fingerprints of declarations that ignore formatting.
//!
//! The hash covers node kinds, nesting and token text. It leaves out comments,
//! whitespace and optional trailing commas. Nesting is included, so a change of
//! indentation in Python counts as the real change it is.

use std::collections::HashSet;

use plat_model::{DeclHashes, Hasher128, NodeKind, TypeFlavor};
use tree_sitter::Node;

use crate::Grammar;
use crate::extract::parse;
use crate::surroundings::{Surroundings, is_comment, outermost};

pub(crate) struct DeclHasher<'a, 'tree> {
    text: &'a str,
    surroundings: &'a Surroundings<'tree>,
    /// Nodes that are hashed as part of some declaration, and so not as part of
    /// the one around it.
    nested: HashSet<usize>,
    /// Whether comments count that say something to the compiler.
    with_remarks: bool,
}

// Markers that keep the encoding unambiguous.
const OPEN: u8 = 1;
const CLOSE: u8 = 2;
const TOKEN: u8 = 3;

impl<'a, 'tree> DeclHasher<'a, 'tree> {
    pub(crate) fn new(
        text: &'a str,
        surroundings: &'a Surroundings<'tree>,
        decls: impl Iterator<Item = Node<'tree>>,
    ) -> Self {
        let mut nested = HashSet::new();
        for decl in decls {
            nested.extend([decl.id(), outermost(decl).id()]);
            nested.extend(surroundings.prelude(decl).iter().map(|node| node.id()));
        }
        DeclHasher { text, surroundings, nested, with_remarks: false }
    }

    pub(crate) fn hash(&self, decl: Node<'tree>, name: Node<'tree>, kind: NodeKind) -> DeclHashes {
        // An alias has no body: what it stands for is all a user of it can see.
        let bodies =
            if kind == NodeKind::Type(TypeFlavor::Alias) { vec![] } else { bodies_of(decl) };
        let docstring = bodies.first().and_then(|&body| docstring_of(body));

        let mut signature = Hasher128::default();
        let mut doc = Hasher128::default();
        for &node in self.surroundings.prelude(decl) {
            if is_comment(node) {
                feed_prose(self.slice(node), &mut doc);
            } else {
                self.feed(node, &[], &mut signature);
            }
        }
        let mut elsewhere = vec![name.id()];
        for body in &bodies {
            // Gaining an initial value also adds a `=` or `;`. That is no change of signature.
            let punctuation = [body.prev_sibling(), body.next_sibling()].into_iter().flatten();
            let punctuation = punctuation.filter(|node| matches!(node.kind(), "=" | ";"));
            elsewhere.push(body.id());
            elsewhere.extend(punctuation.map(|node| node.id()));
        }
        self.feed_decl(decl, outermost(decl), &elsewhere, &mut signature);

        let mut content = Hasher128::default();
        for &body in &bodies {
            let doc_id = docstring.map(|node| node.id());
            self.feed(body, doc_id.as_slice(), &mut content);
        }
        if let Some(docstring) = docstring {
            feed_prose(self.slice(docstring), &mut doc);
        }
        DeclHashes { signature: signature.finish(), body: content.finish(), doc: doc.finish() }
    }

    /// For statements that are the body of something the code does not name.
    pub(crate) fn hash_statements(&self, statements: &[Node<'tree>]) -> DeclHashes {
        let mut body = Hasher128::default();
        for &statement in statements {
            // A function in between is a block of its own.
            if statement.named_child(0).is_none_or(|child| !self.nested.contains(&child.id())) {
                self.feed(statement, &[], &mut body);
            }
        }
        DeclHashes { body: body.finish(), ..DeclHashes::EMPTY }
    }

    fn slice(&self, node: Node) -> &'a str {
        &self.text[node.byte_range()]
    }

    fn feed(&self, root: Node<'tree>, skip: &[usize], out: &mut Hasher128) {
        self.feed_decl(root, root, skip, out);
    }

    /// Hashes the tree under `root`, leaving out the `skip` nodes and every
    /// declaration other than `own`.
    fn feed_decl(&self, own: Node<'tree>, root: Node<'tree>, skip: &[usize], out: &mut Hasher128) {
        let mut cursor = root.walk();
        // A comma counts only once something other than a closing bracket follows it.
        let mut comma = None;
        let mut after_decl = false;
        loop {
            let node = cursor.node();
            let id = node.id();
            let mut descended = false;
            if self.with_remarks && is_comment(node) && is_remark(self.slice(node)) {
                feed_prose(self.slice(node), out);
            } else if is_comment(node) || skip.contains(&id) {
                // Not part of this hash.
            } else if id != own.id() && id != root.id() && self.nested.contains(&id) {
                after_decl = true;
            } else if matches!(node.kind(), "," | ";") && std::mem::take(&mut after_decl) {
                // Separates blocks that are not part of this hash.
            } else if node.kind() == "," {
                // Two in a row mean a gap, as in the JavaScript array `[a, , b]`.
                if let Some(earlier) = comma.replace(node) {
                    self.feed_token(earlier, out);
                }
            } else {
                after_decl = false;
                if let Some(comma) = comma.take()
                    && !matches!(node.kind(), ")" | "]" | "}" | ">")
                {
                    self.feed_token(comma, out);
                }
                // Python gives string contents children only for the escapes in them.
                if node.child_count() == 0 || node.kind() == "string_content" {
                    self.feed_token(node, out);
                } else {
                    out.write(&[OPEN]);
                    out.write(&node.kind_id().to_le_bytes());
                    descended = cursor.goto_first_child();
                }
            }
            if descended {
                continue;
            }
            while !cursor.goto_next_sibling() {
                // With no bracket after it, as in the Python tuple `x = 1,`, the comma has meaning.
                if let Some(comma) = comma.take() {
                    self.feed_token(comma, out);
                }
                if !cursor.goto_parent() {
                    return;
                }
                after_decl = false;
                out.write(&[CLOSE]);
            }
        }
    }

    fn feed_token(&self, node: Node, out: &mut Hasher128) {
        out.write(&[TOKEN]);
        out.write(&node.kind_id().to_le_bytes());
        match node.kind() {
            // Line breaks and indentation around JSX text are formatting.
            "jsx_text" => feed_prose(self.slice(node), out),
            // The kind of an anonymous token is its text.
            _ if node.is_named() => out.write_delimited(self.slice(node).as_bytes()),
            _ => {}
        }
    }
}

/// Hashes a piece of code that stands on its own.
pub(crate) fn feed_code(grammar: Grammar, code: &str, out: &mut Hasher128) {
    let Some(syntax) = grammar.syntax() else { return };
    feed_tree(parse(syntax, code).root_node(), code, out);
}

/// Hashes everything in a file that can have a say in what its code means.
pub(crate) fn feed_tree(root: Node, text: &str, out: &mut Hasher128) {
    let surroundings = Surroundings::new(text, std::iter::empty());
    let hasher = DeclHasher::new(text, &surroundings, std::iter::empty());
    DeclHasher { with_remarks: true, ..hasher }.feed(root, &[], out);
}

/// Whether a compiler reads a comment: for types, as in JavaScript's `/** @type {Order} */` and
/// Python's `# type: Order`, or for other files, as in `/// <reference path="order.ts" />`.
fn is_remark(comment: &str) -> bool {
    ["@", "<reference", "type:"].iter().any(|sign| comment.contains(sign))
}

/// The parts of a declaration that its users do not see.
pub(crate) fn bodies_of(decl: Node) -> Vec<Node> {
    if let Some(body) = decl.child_by_field_name("body") {
        return vec![body];
    }
    // A C# property has a body for each accessor, and may have an initial value as well.
    let mut bodies = Vec::new();
    if let Some(accessors) = decl.child_by_field_name("accessors") {
        let mut cursor = accessors.walk();
        let accessors = accessors.children(&mut cursor);
        bodies.extend(accessors.filter_map(|accessor| accessor.child_by_field_name("body")));
    }
    let value = ["value", "right"].iter().find_map(|field| decl.child_by_field_name(field));
    if let Some(value) = value.or_else(|| initial_value(decl)) {
        // For `const f = (x) => ...`, the parameters are part of the signature.
        bodies.push(value.child_by_field_name("body").unwrap_or(value));
    }
    bodies
}

/// What a C# field or record parameter starts out as. The grammar has no name for that part.
fn initial_value(decl: Node) -> Option<Node> {
    if !matches!(decl.kind(), "variable_declarator" | "parameter") {
        return None;
    }
    let mut cursor = decl.walk();
    decl.children(&mut cursor).skip_while(|child| child.kind() != "=").nth(1)
}

/// A string alone on the first line of a Python body.
fn docstring_of(body: Node) -> Option<Node> {
    let first = body.named_child(0).filter(|_| body.kind() == "block")?;
    let string = first
        .child(0)
        .filter(|_| first.kind() == "expression_statement" && first.child_count() == 1)?;
    (string.kind() == "string").then_some(first)
}

/// Hashes text word by word, so that wrapping and indentation do not matter.
pub(crate) fn feed_prose(text: &str, out: &mut Hasher128) {
    for word in text.split_whitespace().filter(|&word| !matches!(word, "*" | "///" | "//!")) {
        out.write_delimited(word.as_bytes());
    }
}
