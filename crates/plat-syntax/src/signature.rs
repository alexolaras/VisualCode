//! What a declaration says about itself after its name, on one line and without its body.

use plat_model::{Name, NodeKind, TypeFlavor};
use tree_sitter::Node;

use crate::extract::span;
use crate::hashing::bodies_of;
use crate::surroundings::is_comment;

/// Longer ones are cut off. They would not fit on any block.
const LONGEST: usize = 300;

/// The parameters and the result of a function, the type of a variable, or what a class extends,
/// such as `(id: string): Promise<User>`.
///
/// It is written as in the code, apart from line breaks. Only a type in front of the name moves
/// to where other languages have it, so that all blocks can be read the same way.
pub(crate) fn signature(text: &str, decl: Node, name: Node, kind: NodeKind) -> Name {
    if matches!(kind, NodeKind::Module | NodeKind::Macro) {
        return Name::default();
    }
    // What an alias stands for is all there is to say about it.
    let is_alias = kind == NodeKind::Type(TypeFlavor::Alias);
    let bodies = if is_alias { vec![] } else { bodies_of(decl) };
    let bodies: Vec<usize> = bodies.iter().map(Node::id).collect();
    let type_in_front = type_in_front(decl, name);
    let type_goes_to = parameters_end(decl).unwrap_or(name.end_byte());

    let mut line = Line { text, out: String::new(), end: name.end_byte() };
    let mut before = type_in_front;
    let mut pending = vec![decl];
    while let Some(node) = pending.pop() {
        if node.end_byte() <= name.end_byte() || is_comment(node) || bodies.contains(&node.id()) {
            continue;
        }
        if node.start_byte() >= type_goes_to
            && let Some(before) = before.take()
        {
            line.add_type(before);
        }
        // Some strings have children only for the escapes in them.
        if node.child_count() == 0 || node.kind() == "string_content" {
            line.add(node);
        } else {
            let mut children: Vec<Node> = node.children(&mut node.walk()).collect();
            children.reverse();
            pending.append(&mut children);
        }
    }
    if let Some(before) = before {
        line.add_type(before);
    }
    line.finish(is_alias, decl.kind() == "pair")
}

/// Tokens of the code, one after the other.
struct Line<'a> {
    text: &'a str,
    out: String,
    /// Where the last token ends in the code.
    end: usize,
}

impl Line<'_> {
    fn add(&mut self, token: Node) {
        let code = span(token).of(self.text);
        if code.starts_with([',', ';']) {
            self.out.truncate(self.out.trim_end().len());
        }
        // Unions with a line for each type have one more of these at the beginning.
        if code == "|" && self.out.ends_with([':', '=', '(', '<', '[', ',']) {
            self.end = token.end_byte();
            return;
        }
        let gap = &self.text[self.end.min(token.start_byte())..token.start_byte()];
        if gap.contains('\n') {
            // Someone put each part on a line of its own. On a single one, that leaves too much.
            if code.starts_with([')', ']', '}', '>']) && self.out.ends_with([',', ';']) {
                self.out.pop();
            }
            let is_tight = self.out.ends_with(['(', '[', '<'])
                || code.starts_with([')', ']', '>', '.', ',', ';']);
            if !is_tight {
                self.space();
            }
        } else if !gap.is_empty() && !code.starts_with([',', ';']) {
            self.space();
        }
        for word in code.split_inclusive(char::is_whitespace) {
            self.out.push_str(word.trim_end());
            if word.ends_with(char::is_whitespace) {
                self.space();
            }
        }
        self.end = token.end_byte();
    }

    /// Adds a type the way most languages write it after a name.
    fn add_type(&mut self, node: Node) {
        self.out.truncate(self.out.trim_end().len());
        self.out.push_str(": ");
        let code = span(node).of(self.text);
        self.out.push_str(&code.split_whitespace().collect::<Vec<_>>().join(" "));
    }

    fn space(&mut self) {
        if !self.out.is_empty() && !self.out.ends_with(' ') {
            self.out.push(' ');
        }
    }

    /// Leaves out the punctuation that only belongs to the body, as in `const f = (x) => x` or
    /// `def f(x):`. In an object, there is also some between a name and its value.
    fn finish(self, is_alias: bool, is_in_object: bool) -> Name {
        let mut out = self.out.trim();
        if !is_alias {
            let assigned = if is_in_object { ':' } else { '=' };
            out = out.strip_prefix(assigned).unwrap_or(out).trim_start();
            // The block shows that already.
            for keyword in ["function", "class"] {
                let rest = out.strip_prefix(keyword);
                let rest = rest.filter(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()));
                out = rest.unwrap_or(out).trim_start();
            }
        }
        for end in [";", "=>", "=", ":"] {
            out = out.strip_suffix(end).unwrap_or(out).trim_end();
        }
        match out.char_indices().nth(LONGEST) {
            Some((end, _)) => format!("{}…", out[..end].trim_end()).into(),
            None => out.into(),
        }
    }
}

/// The type of something in C#, where it comes before the name.
fn type_in_front<'tree>(decl: Node<'tree>, name: Node) -> Option<Node<'tree>> {
    let around = decl.parent().filter(|_| decl.kind() == "variable_declarator");
    let holder = around.filter(|around| around.child_by_field_name("type").is_some());
    let holder = holder.unwrap_or(decl);
    let found = ["returns", "type"].iter().find_map(|field| holder.child_by_field_name(field));
    found.filter(|found| found.end_byte() <= name.start_byte())
}

/// Where the parameters of a declaration end, or else its type parameters.
fn parameters_end(decl: Node) -> Option<usize> {
    let mut cursor = decl.walk();
    let children = decl.children(&mut cursor);
    let lists = children.filter(|child| {
        matches!(
            child.kind(),
            "type_parameter_list" | "parameter_list" | "bracketed_parameter_list"
        )
    });
    lists.last().map(|list| list.end_byte())
}

#[cfg(test)]
mod tests {
    use super::LONGEST;
    use crate::{Grammar, extract};

    fn signature(path: &str, code: &str) -> String {
        let facts = extract(Grammar::for_path(path).unwrap(), code);
        facts.decls[0].signature.to_string()
    }

    #[test]
    fn line_breaks_make_no_difference() {
        let short = "(id: string, { a, b }: Options): Promise<Map<string, number>>";
        assert_eq!(signature("a.ts", &format!("function load{short} {{ return x }}")), short);
        let long = "function load(
            // Whose it is.
            id: string,
            {
                a,
                b,
            }: Options,
        ): Promise<
            Map<string, number>
        > { return x }";
        assert_eq!(signature("a.ts", long), short);
        let union = "type Shape =\n  | Circle\n  | Square;";
        assert_eq!(signature("a.ts", union), "= Circle | Square");
        let chained = "class A { Task<int>\n  Load(\n int a,\n  int b)\n  where T : new() { } }";
        let facts = extract(Grammar::for_path("a.cs").unwrap(), chained);
        assert_eq!(facts.decls[1].signature, "(int a, int b): Task<int> where T : new()");
    }

    #[test]
    fn it_ends_where_the_body_begins() {
        for (code, expected) in [
            ("const f = (x: number) => x + 1;", "(x: number)"),
            ("const f: Handler = async (x) => x;", ": Handler = async (x)"),
            ("const f = function (x) {};", "(x)"),
            ("const size: number = 4;", ": number"),
            ("const size = 4;", ""),
            ("type Size = number | string;", "= number | string"),
            ("class A extends B<C> implements D {}", "extends B<C> implements D"),
            ("class functional {}", ""),
        ] {
            assert_eq!(signature("a.ts", code), expected, "{code}");
        }
        assert_eq!(signature("a.py", "def f(x: int) -> str:\n    return ''"), "(x: int) -> str");
    }

    #[test]
    fn a_very_long_one_is_cut_off() {
        let code = format!("type Size = {};", "'größer' | ".repeat(100) + "4");
        let signature = signature("a.ts", &code);
        assert!(signature.ends_with('…'));
        assert!(signature.chars().count() <= LONGEST + 1);
    }
}
