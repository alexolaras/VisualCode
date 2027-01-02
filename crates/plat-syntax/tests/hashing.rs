//! Hashes must ignore formatting and nothing else.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

use plat_model::DeclHashes;
use plat_syntax::{FileFacts, Grammar, extract};
use proptest::prelude::*;
use tree_sitter::{Node, Parser};

const FIXTURES: [&str; 9] = [
    "rust.rs",
    "typescript.ts",
    "component.tsx",
    "javascript.js",
    "python.py",
    "csharp.cs",
    "toplevel.cs",
    "component.vue",
    "options.vue",
];

fn fixture(name: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/syntax").join(name),
    )
    .unwrap()
}

/// Every declaration by its path within the file, with its hashes.
fn fingerprint(facts: &FileFacts) -> Vec<(String, DeclHashes)> {
    (0..facts.decls.len() as u32)
        .map(|index| {
            let path: String = facts.local_path(index).iter().map(ToString::to_string).collect();
            (path, facts.decls[index as usize].hashes)
        })
        .collect()
}

fn hashes(grammar: Grammar, text: &str) -> Vec<(String, DeclHashes)> {
    let facts = extract(grammar, text);
    assert!(!facts.has_errors, "test input must parse:\n{text}");
    fingerprint(&facts)
}

/// The tokens of a file. Literals and comments stay whole, since the space inside them matters.
fn tokens<'a>(node: Node, text: &'a str, out: &mut Vec<(&'a str, bool)>) {
    let comment = node.kind().ends_with("comment");
    let whole =
        comment || node.kind().ends_with("literal") || matches!(node.kind(), "lifetime" | "string");
    if whole || node.child_count() == 0 {
        out.push((text[node.byte_range()].trim_end(), comment));
    } else {
        for child in node.children(&mut node.walk()) {
            tokens(child, text, out);
        }
    }
}

proptest! {
    /// Rust gives whitespace between tokens no meaning, so any respacing must hash the same.
    #[test]
    fn respacing_changes_no_hash(gaps in prop::collection::vec("[ \t\n]{1,3}", 64), keep_comments: bool) {
        let text = fixture("rust.rs");
        let mut parser = Parser::new();
        parser.set_language(&tree_sitter_rust::LANGUAGE.into()).unwrap();
        let mut parts = Vec::new();
        tokens(parser.parse(&text, None).unwrap().root_node(), &text, &mut parts);
        let mut respaced = String::new();
        for (i, (token, comment)) in parts.into_iter().enumerate() {
            let is_doc = token.starts_with("///") || token.starts_with("//!");
            if comment && !is_doc && !keep_comments {
                continue;
            }
            respaced.push_str(token);
            respaced.push_str(if comment { "\n" } else { &gaps[i % gaps.len()] });
        }
        prop_assert_eq!(hashes(Grammar::Rust, &respaced), hashes(Grammar::Rust, &text));
    }

    /// Changing one letter or digit changes the declaration that owns it, and no other.
    #[test]
    fn an_edit_changes_only_its_owner(which in 0..FIXTURES.len(), at: prop::sample::Index, with in "[a-z]") {
        let text = fixture(FIXTURES[which]);
        let grammar = Grammar::for_path(FIXTURES[which]).unwrap();
        let before = extract(grammar, &text);
        let editable: Vec<usize> = text
            .char_indices()
            .filter(|&(i, c)| c.is_ascii_alphanumeric() && before.enclosing(i as u32).is_some())
            .map(|(i, _)| i)
            .collect();
        let at = editable[at.index(editable.len())];
        let new = if text.as_bytes()[at].is_ascii_digit() { "7" } else { &with };
        prop_assume!(!text[at..].starts_with(new));
        // Plain comments are the one thing that may change without a trace.
        let line = &text[text[..at].rfind('\n').map_or(0, |i| i + 1)..at];
        prop_assume!(!line.contains("// ") && !line.contains("<!--"));
        // A C# directive belongs to the lines around it, not to a declaration.
        prop_assume!(grammar != Grammar::CSharp || !line.trim_start().starts_with('#'));

        let mut edited = text.clone();
        edited.replace_range(at..=at, new);
        let after = extract(grammar, &edited);
        let (old, new) = (fingerprint(&before), fingerprint(&after));
        prop_assert_ne!(&old, &new, "edit at byte {} went unnoticed: {}", at, line);
        // Only the text of a doc comment can change without a change of the code.
        let without_docs = |all: &[(String, DeclHashes)]| {
            all.iter().map(|(path, it)| (path.clone(), it.signature, it.body)).collect::<Vec<_>>()
        };
        if without_docs(&old) != without_docs(&new) {
            prop_assert_ne!(before.code, after.code, "edit at byte {} went unnoticed: {}", at, line);
        }

        // If the structure survived, the damage must stay where the edit was.
        let paths = |all: &[(String, DeclHashes)]| all.iter().map(|(path, _)| path.clone()).collect::<Vec<_>>();
        if !after.has_errors && paths(&old) == paths(&new) {
            let changed: Vec<u32> = (0..old.len()).filter(|&i| old[i].1 != new[i].1).map(|i| i as u32).collect();
            prop_assert_eq!(changed, vec![before.enclosing(at as u32).unwrap()], "edit at byte {}: {}", at, line);
        }
    }
}

/// Compares the first declaration of two snippets, part by part.
fn compare(grammar: Grammar, a: &str, b: &str) -> [bool; 3] {
    same_parts(hashes(grammar, a)[0].1, hashes(grammar, b)[0].1)
}

fn same_parts(a: DeclHashes, b: DeclHashes) -> [bool; 3] {
    [a.signature == b.signature, a.body == b.body, a.doc == b.doc]
}

const SAME: [bool; 3] = [true, true, true];
const SIGNATURE: [bool; 3] = [false, true, true];
const BODY: [bool; 3] = [true, false, true];
const DOC: [bool; 3] = [true, true, false];

#[test]
fn formatting_is_not_a_change() {
    use Grammar::{Python, Rust, Tsx, TypeScript};
    let cases = [
        (
            Rust,
            "fn f(a: u8, b: u8) { g(a, b) }",
            "fn f(\n  a: u8,\n  b: u8,\n) {\n  g(\n    a,\n    b,\n  ) // why\n}",
        ),
        (Rust, "enum E { A, B }", "enum E {\n  A,\n  // note\n  B,\n}"),
        (
            TypeScript,
            "const f = (a: X, b?: Y) => [a, b];",
            "const f = (\n  a: X,\n  b?: Y,\n) => [\n  a,\n  b,\n];",
        ),
        (
            Tsx,
            "const f = () => <p>Hello there</p>;",
            "const f = () => (<p>\n  Hello\n  there\n</p>);"
                .replace(['(', ')'], "")
                .replacen("=  =>", "= () =>", 1)
                .leak(),
        ),
        (
            Python,
            "def f(a, b):\n  return [a, b]\n",
            "def f(\n    a,\n    b,\n):\n    # why\n    return [\n        a,\n        b,\n    ]\n",
        ),
    ];
    for (grammar, a, b) in cases {
        assert_eq!(compare(grammar, a, b), SAME, "{a}\n---\n{b}");
    }
}

#[test]
fn real_changes_land_in_the_right_part() {
    use Grammar::{JavaScript, Python, Rust, TypeScript};
    let cases = [
        (Rust, "fn f() -> u8 { 1 }", "fn f() -> u16 { 1 }", SIGNATURE),
        (Rust, "fn f() {}", "pub fn f() {}", SIGNATURE),
        (Rust, "fn f() {}", "#[inline]\nfn f() {}", SIGNATURE),
        (Rust, "fn f() { a; b }", "fn f() { b; a }", BODY),
        (Rust, "/// Old.\nfn f() {}", "/// New.\nfn f() {}", DOC),
        (Rust, "type A = u8;", "type A = u16;", SIGNATURE),
        (TypeScript, "function f(a: X) { g(a) }", "function f(a: Y) { g(a) }", SIGNATURE),
        (TypeScript, "const f = (a: X) => a;", "export const f = (a: X) => a;", SIGNATURE),
        (TypeScript, "const f = (a: X) => a;", "const f = (a: X) => a.b;", BODY),
        (TypeScript, "/** Old. */\nconst f = 1;", "/** New. */\nconst f = 1;", DOC),
        (JavaScript, "const s = 'a  b';", "const s = 'a b';", BODY),
        (JavaScript, "const s = [a,,b];", "const s = [a,b];", BODY),
        (
            Python,
            "def f():\n  a()\n  if b:\n    c()\n    d()\n",
            "def f():\n  a()\n  if b:\n    c()\n  d()\n",
            BODY,
        ),
        (Python, "@old\ndef f(): pass\n", "@new\ndef f(): pass\n", SIGNATURE),
        (Python, "def f():\n  'Old.'\n  a()\n", "def f():\n  'New.'\n  a()\n", DOC),
        (Python, "x = 1\n", "x = 1,\n", BODY),
        (Python, "x = 'a \\n \\n b'\n", "x = 'a \\n\\n b'\n", BODY),
    ];
    for (grammar, a, b, expected) in cases {
        assert_eq!(
            compare(grammar, a, b),
            expected,
            "[signature, body, doc] unchanged?\n{a}\n---\n{b}"
        );
    }
}

/// C# members need a class around them, so here it is the innermost declaration that counts.
#[test]
fn changes_to_csharp_members_land_in_the_right_part() {
    let cases = [
        ("int A { get; }", "int A\n{\n    get;\n}", SAME),
        ("int A { get; }", "int A { get; set; }", SIGNATURE),
        ("int A { get; set; }", "int A { get; private set; }", SIGNATURE),
        ("int A { get { return 1; } }", "int A { get { return 2; } }", BODY),
        ("int A => 1;", "int A => 2;", BODY),
        ("int A { get; }", "int A { get; } = 1;", BODY),
        ("int A = 1;", "int A = 2;", BODY),
        ("int A;", "int A = 1;", BODY),
        ("int A;", "long A;", SIGNATURE),
        ("void A() { }", "[Old] void A() { }", SIGNATURE),
        ("void A() { }", "#region R\nvoid A() { }\n#endregion", SAME),
        ("/// Old.\nvoid A() { }", "/// New.\nvoid A() { }", DOC),
        ("/// Two lines.\nvoid A() { }", "/// Two\n/// lines.\nvoid A() { }", SAME),
    ];
    for (a, b, expected) in cases {
        let [old, new] =
            [a, b].map(|member| hashes(Grammar::CSharp, &format!("class C {{\n{member}\n}}\n")));
        let class = if a.starts_with("///") { "docs" } else { "members" };
        assert_eq!(
            same_parts(old[0].1, new[0].1),
            SAME,
            "{class} are not part of the class\n{a}\n---\n{b}"
        );
        assert_eq!(
            same_parts(old[1].1, new[1].1),
            expected,
            "[signature, body, doc] unchanged?\n{a}\n---\n{b}"
        );
    }
}

/// The template is one block. Its markup is compared word by word, its code as code.
#[test]
fn changes_to_a_vue_template_count_only_if_they_mean_something() {
    let hash = |markup: &str| {
        let hashes = hashes(Grammar::Vue, &format!("<template>{markup}</template>"));
        assert_eq!(hashes.len(), 1, "{markup}");
        hashes[0].1
    };
    let cases = [
        ("<p>Hello there</p>", "\n  <p>\n    Hello\n    there\n  </p>\n", true),
        ("<p a='1' b />", "<p\n  a=\"1\"\n  b\n></p>", true),
        ("<p>a</p>", "<!-- note --><p>a</p>", true),
        ("<p>{{ f( a,b ) }}</p>", "<p>{{f(a, b)}}</p>", true),
        ("<p :a='{ b: f(c) }' />", "<p :a=\"{\n  b: f(c),\n}\" />", true),
        ("<p>a</p>", "<b>a</b>", false),
        ("<p>a</p><b />", "<p>a<b /></p>", false),
        ("<p>a</p>", "<p>{{ a }}</p>", false),
        ("<p a='b' />", "<p :a='b' />", false),
        ("<p :a='f(b)' />", "<p :a='f(c)' />", false),
        ("<p @a='f()' />", "<p @a='g()' />", false),
        ("<p v-for='a in b' />", "<p v-for='a in c' />", false),
        ("<p #a='{ b }' />", "<p #a='{ c }' />", false),
    ];
    for (a, b, same) in cases {
        assert_eq!(hash(a) == hash(b), same, "{a}\n---\n{b}");
    }
}

/// In `int A, B;` the type belongs to both fields, and neither owns the statement.
#[test]
fn fields_declared_together_share_their_type() {
    let [old, retyped, extended] = ["int A, B = 1;", "long A, B = 1;", "int A, B = 2;"]
        .map(|field| extract(Grammar::CSharp, &format!("class C {{ {field} }}")));
    let compare = |new: &FileFacts, field: usize| {
        same_parts(old.decls[field].hashes, new.decls[field].hashes)
    };
    assert_eq!([0, 1, 2].map(|field| compare(&retyped, field)), [SAME, SIGNATURE, SIGNATURE]);
    assert_eq!([0, 1, 2].map(|field| compare(&extended, field)), [SAME, SAME, BODY]);
    let extents = [1, 2].map(|field| old.decls[field].extent.of("class C { int A, B = 1; }"));
    assert_eq!(extents, ["A", "B = 1"]);
}

/// Renames are found by looking for the same code under a new name.
#[test]
fn a_file_stays_the_same_if_only_people_see_a_difference() {
    use Grammar::{CSharp, JavaScript, Python, TypeScript, Vue};
    let code = |grammar, text| extract(grammar, text).code;
    let same = [
        (TypeScript, "a();\nconst b = [1, 2];", "// Why.\na()  ;\n\nconst b = [\n  1,\n  2,\n];"),
        (TypeScript, "/** One. */\nfunction a() {}", "/** Two. */\nfunction a() {}"),
        (CSharp, "/// <summary>One</summary>\nclass A { }", "class A\n{\n}"),
        (Vue, "<script>\na()\n</script>", "<!-- Hm. -->\n<script>a() // Why.\n</script>"),
        (
            Vue,
            "<template><p>a b</p></template>",
            "<template>\n<p>a\nb</p></template><style>p {}</style>",
        ),
    ];
    for (grammar, a, b) in same {
        assert!(code(grammar, a) == code(grammar, b), "{a}\n---\n{b}");
    }
    let different = [
        // The name, and what is outside of all declarations.
        (TypeScript, "function a() {}", "function b() {}"),
        (TypeScript, "import { a } from './a'", "import { a } from './b'"),
        // Comments that a compiler reads.
        (TypeScript, "a()", "/// <reference types=\"node\" />\na()"),
        (JavaScript, "/** @type {A} */\nlet a", "/** @type {B} */\nlet a"),
        (Python, "a = []  # type: A", "a = []  # type: B"),
        (Python, "if a:\n  b()\nc()", "if a:\n  b()\n  c()"),
        (Vue, "<script>a()</script>", "<script>b()</script>"),
        (Vue, "<script lang=\"ts\">a()</script>", "<script lang=\"ts\" generic=\"T\">a()</script>"),
        (Vue, "<template><p>a</p></template>", "<template><p>b</p></template>"),
    ];
    for (grammar, a, b) in different {
        assert!(code(grammar, a) != code(grammar, b), "{a}\n---\n{b}");
    }
}

#[test]
fn the_name_is_not_part_of_the_hash() {
    assert_eq!(
        compare(Grammar::Rust, "fn before(x: u8) { g(x) }", "fn after(x: u8) { g(x) }"),
        SAME
    );
    assert_eq!(compare(Grammar::Python, "class A:\n  x = 1\n", "class B:\n  x = 1\n"), SAME);
}

/// A new member is a new block. The type that holds it did not change.
#[test]
fn members_do_not_count_towards_their_container() {
    let cases = [
        (Grammar::Rust, "enum E { A, B }", "enum E { A, C(u8), B, D }"),
        (Grammar::Rust, "struct S { a: u8 }", "struct S { a: u16, b: u8 }"),
        (Grammar::TypeScript, "interface I { a: X; }", "interface I { a: X; b(): Y; c: Z }"),
        (Grammar::TypeScript, "class C { a() {} }", "class C { a() { x() } b = 1; }"),
        (
            Grammar::Python,
            "class C:\n  def a(self): pass\n",
            "class C:\n  def a(self): pass\n  def b(self): pass\n",
        ),
        (
            Grammar::Python,
            "class C:\n  @old\n  def a(self): pass\n",
            "class C:\n  @new\n  def a(self): pass\n",
        ),
        (Grammar::Rust, "mod m { #[old] fn f() {} }", "mod m { #[new] fn f() {} }"),
        (Grammar::CSharp, "class C { int a; }", "class C { int a; [Old] void B() { } }"),
        (Grammar::CSharp, "class C { }", "class C {\n#region R\n#endregion\n}"),
        (Grammar::CSharp, "record R(int A);", "record R(int A, int B = 1);"),
        (Grammar::CSharp, "Go();", "Go(); void Go() { } class C { }"),
    ];
    for (grammar, a, b) in cases {
        assert_eq!(compare(grammar, a, b), SAME, "{a}\n---\n{b}");
    }
}
