use std::collections::HashMap;

use plat_model::Span;
use tree_sitter::Node;

use crate::extract::span;

/// Finds the things written around a declaration that belong to it: modifiers
/// such as `export`, decorators, attributes and doc comments.
pub(crate) struct Surroundings<'tree> {
    /// Attributes, decorators and doc comments, by the id of the node they precede.
    preludes: HashMap<usize, Vec<Node<'tree>>>,
}

impl<'tree> Surroundings<'tree> {
    pub(crate) fn new(text: &str, decls: impl Iterator<Item = Node<'tree>>) -> Self {
        let mut parents = HashMap::new();
        for decl in decls {
            if let Some(parent) = outermost(decl).parent() {
                parents.insert(parent.id(), parent);
            }
        }
        // One pass per parent keeps this linear even for an enum with thousands of variants.
        let mut preludes = HashMap::new();
        for parent in parents.into_values() {
            let mut pending = Vec::new();
            for child in parent.children(&mut parent.walk()) {
                if is_comment(child) {
                    if is_doc_comment(child, text) {
                        pending.push(child);
                    }
                } else if matches!(child.kind(), "attribute_item" | "decorator") {
                    pending.push(child);
                } else if !pending.is_empty() {
                    preludes.insert(child.id(), std::mem::take(&mut pending));
                }
            }
        }
        Surroundings { preludes }
    }

    pub(crate) fn prelude(&self, decl: Node<'tree>) -> &[Node<'tree>] {
        self.preludes.get(&outermost(decl).id()).map_or(&[], Vec::as_slice)
    }

    /// Everything that would have to be cut and pasted to move the declaration.
    pub(crate) fn extent(&self, decl: Node<'tree>) -> Span {
        // `const a = 1, b = 2` is one statement, but neither name owns all of it.
        let is_variable = |node: &Node| node.kind() == "variable_declarator";
        if let Some(list) = decl.parent().filter(|_| is_variable(&decl))
            && list.named_children(&mut list.walk()).filter(is_variable).count() > 1
        {
            return span(decl);
        }
        let outer = outermost(decl);
        let start = self.prelude(decl).first().map_or(span(outer), |first| span(*first)).start;
        Span::new(start, span(outer).end)
    }
}

/// The node that holds a declaration together with its modifiers.
pub(crate) fn outermost(decl: Node) -> Node {
    let mut outer = decl;
    while let Some(parent) = outer.parent()
        && matches!(
            parent.kind(),
            "export_statement"
                | "ambient_declaration"
                | "lexical_declaration"
                | "variable_declaration"
                | "field_declaration"
                | "event_field_declaration"
                | "decorated_definition"
        )
    {
        outer = parent;
    }
    outer
}

pub(crate) fn is_comment(node: Node) -> bool {
    match node.kind() {
        "comment" | "line_comment" | "block_comment" | "documentation_comment" => true,
        // C# directives that only editors and linters read.
        "preproc_region" | "preproc_endregion" | "preproc_pragma" => true,
        // The grammar puts the `#` of a directive in front of it, not inside.
        "#" => node
            .next_sibling()
            .is_some_and(|next| next.kind().starts_with("preproc_") && is_comment(next)),
        _ => false,
    }
}

fn is_doc_comment(node: Node, text: &str) -> bool {
    node.child_by_field_name("outer").is_some()
        || node.kind() == "documentation_comment"
        || node.kind() == "comment" && span(node).of(text).starts_with("/**")
}
