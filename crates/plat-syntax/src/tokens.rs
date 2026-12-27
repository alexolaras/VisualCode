//! What the pieces of some code are, so that people can read it more easily in colors.

use plat_model::{NodeKind, RefKind, Span};
use serde::Serialize;
use tree_sitter::Node;

use crate::extract::{parse, span};
use crate::surroundings::is_comment;
use crate::vue::code_of_component;
use crate::{Decl, FileFacts, Grammar};

/// A piece of code that gets a color. All others, such as brackets and the names of variables, have
/// none.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Token {
    Comment,
    Keyword,
    /// The name of a type, or a tag.
    Type,
    /// The name of a function where it is declared or called.
    Function,
    String,
    Number,
}

/// Finds them all, in source order. They never overlap.
///
/// The syntax tree does not say whether a name stands for a type or a function in every language,
/// but the facts about the file do.
pub(crate) fn tokens(grammar: Grammar, text: &str, facts: &FileFacts) -> Vec<(Span, Token)> {
    let mut tokens = Vec::new();
    if grammar == Grammar::Vue {
        code_of_component(text, &mut tokens);
    } else {
        add_tokens(grammar, text, 0, &mut tokens);
    }
    tokens.extend(facts.decls.iter().filter_map(|decl| Some((decl.name_span, declared(decl)?))));
    tokens.extend(facts.sites.iter().filter_map(|site| Some((site.span, used(site.kind)?))));
    tokens.retain(|(span, _)| !span.is_empty());
    // What the tree says comes first, because the sorting is stable. So `this` stays a keyword, even
    // if it calls a constructor.
    tokens.sort_by_key(|(span, _)| (span.start, span.end));
    let mut end = 0;
    tokens.retain(|(span, _)| {
        let is_free = span.start >= end;
        end = end.max(span.end);
        is_free
    });
    tokens
}

/// Adds what the syntax tree of some code says. The code starts at `offset` in its file.
pub(crate) fn add_tokens(
    grammar: Grammar,
    code: &str,
    offset: u32,
    tokens: &mut Vec<(Span, Token)>,
) {
    let Some(syntax) = grammar.syntax() else { return };
    let tree = parse(syntax, code);
    let mut add = |node: Node, token| {
        let Span { start, end } = span(node);
        tokens.push((Span::new(start + offset, end + offset), token));
    };
    // Each with whether it is a part of a string.
    let mut pending = vec![(tree.root_node(), false)];
    while let Some((node, in_string)) = pending.pop() {
        let kind = node.kind();
        if is_comment(node) {
            add(node, Token::Comment);
        } else if matches!(kind, "predefined_type" | "primitive_type" | "type_identifier") {
            add(node, Token::Type);
        } else if node.child_count() == 0 || kind == "string_content" {
            if in_string || is_string(node) {
                add(node, Token::String);
            } else if is_number(node) {
                add(node, Token::Number);
            } else if is_keyword(node, code) {
                add(node, Token::Keyword);
            }
        } else {
            // A string may have code in it.
            let is_code = matches!(kind, "template_substitution" | "interpolation");
            let in_string = !is_code && (in_string || is_string(node));
            if let Some(name) = node.child_by_field_name("name").filter(|_| is_tag(node)) {
                add(name, Token::Type);
            }
            pending.extend(node.children(&mut node.walk()).map(|child| (child, in_string)));
        }
    }
}

fn is_string(node: Node) -> bool {
    // The TypeScript type `string` has that kind too.
    node.is_named()
        && (node.kind().contains("string")
            || matches!(node.kind(), "regex" | "character_literal" | "char_literal"))
}

fn is_number(node: Node) -> bool {
    let kinds = ["number", "integer", "float", "integer_literal", "real_literal", "float_literal"];
    node.is_named() && kinds.contains(&node.kind())
}

/// Keywords are what the grammar itself spells out. Some grammars have named nodes for a few, such
/// as `this`, but those are called like that too. Python writes `True` with a capital letter.
fn is_keyword(node: Node, code: &str) -> bool {
    let word = span(node).of(code);
    let is_word = word.starts_with(|c: char| c.is_ascii_alphabetic());
    // Anyone may call a variable `identifier`.
    let is_spelled_out = word.eq_ignore_ascii_case(node.kind()) && word != "identifier";
    is_word && (is_spelled_out || node.kind() == "null_literal")
}

fn is_tag(node: Node) -> bool {
    matches!(
        node.kind(),
        "jsx_opening_element" | "jsx_closing_element" | "jsx_self_closing_element"
    )
}

fn declared(decl: &Decl) -> Option<Token> {
    match decl.kind {
        NodeKind::Type(_) => Some(Token::Type),
        NodeKind::Callable(_) | NodeKind::Macro => Some(Token::Function),
        _ => None,
    }
}

fn used(kind: RefKind) -> Option<Token> {
    match kind {
        RefKind::Call | RefKind::Macro | RefKind::Decorate => Some(Token::Function),
        RefKind::Render
        | RefKind::TypeUse
        | RefKind::Instantiate
        | RefKind::Implements
        | RefKind::Extends => Some(Token::Type),
        RefKind::Import | RefKind::Read | RefKind::Write | RefKind::Override => None,
    }
}
