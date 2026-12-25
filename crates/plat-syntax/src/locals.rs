use std::collections::HashMap;

use plat_model::Span;
use tree_sitter::Node;

use crate::extract::span;

/// The name in `const { size } = options`.
const SHORTHAND: &str = "shorthand_property_identifier_pattern";

/// The local variables and parameters in a file of JavaScript or TypeScript.
///
/// They are no blocks, so nothing on the map can stand for them. There are far too many to ask a
/// language server about each use, and it takes no compiler to tell what they are: a name always
/// stands for the innermost thing around it that is called like that.
#[derive(Default)]
pub(crate) struct Locals<'a> {
    /// By name: where it is known, and whether it stands for a local variable or parameter there.
    /// If not, it is a function or class inside of another function.
    scopes: HashMap<&'a str, Vec<(Span, bool)>>,
}

impl<'a> Locals<'a> {
    /// Adds a name at the place where it is introduced. Does nothing if all of the file knows it.
    pub(crate) fn add(&mut self, name: Node, is_local: bool, text: &'a str) {
        let is_member = !matches!(name.kind(), "identifier" | "type_identifier" | SHORTHAND);
        if let Some(scope) = scope(name).filter(|_| !is_member) {
            self.scopes.entry(span(name).of(text)).or_default().push((span(scope), is_local));
        }
    }

    /// Whether this use of a name is one of a local variable or parameter.
    pub(crate) fn covers(&self, name: Node, text: &str) -> bool {
        // Others are the names of members and types.
        if !matches!(name.kind(), "identifier" | "shorthand_property_identifier") {
            return false;
        }
        let at = name.start_byte() as u32;
        let scopes = self.scopes.get(span(name).of(text)).into_iter().flatten();
        let around = scopes.filter(|(scope, _)| scope.contains(at));
        around.min_by_key(|(scope, _)| scope.len()).is_some_and(|&(_, is_local)| is_local)
    }
}

/// The code that knows a name, given the place where it is introduced. `None` if that is all of the
/// file, or if this place only assigns to something that exists already.
fn scope(name: Node) -> Option<Node> {
    // `var` is known in all of the function, even before that line.
    let mut in_function = false;
    let mut inner = name;
    while let Some(node) = inner.parent() {
        match node.kind() {
            "formal_parameters" => return node.parent(),
            "arrow_function"
            | "function_expression"
            | "function_declaration"
            | "generator_function"
            | "generator_function_declaration"
            | "method_definition"
                if name.parent() != Some(node) || node.kind() == "arrow_function" =>
            {
                return Some(node);
            }
            "variable_declaration" => in_function = true,
            "statement_block" | "switch_body" | "for_statement" | "catch_clause"
                if !in_function =>
            {
                return Some(node);
            }
            "for_in_statement" => match node.child_by_field_name("kind") {
                Some(kind) if kind.kind() == "var" => in_function = true,
                Some(_) => return Some(node),
                None => return None,
            },
            // As in `[a, b] = [b, a]`.
            "assignment_expression" => return None,
            _ => {}
        }
        inner = node;
    }
    None
}
