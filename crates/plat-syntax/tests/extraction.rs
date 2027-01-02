//! Snapshots of everything extracted from one representative file per grammar.

#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use plat_model::{LineCol, LineIndex, RefKind};
use plat_syntax::{FileFacts, Grammar, extract};

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/syntax").join(name);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn key(facts: &FileFacts, index: Option<u32>) -> String {
    match index {
        Some(index) => facts.local_path(index).iter().map(ToString::to_string).collect(),
        None => "(file)".into(),
    }
}

fn describe(name: &str) -> String {
    let text = fixture(name);
    let facts = extract(Grammar::for_path(name).unwrap(), &text);
    let lines = LineIndex::new(&text);
    let mut out = String::new();
    writeln!(out, "clean parse: {}\n\ndeclarations", !facts.has_errors).unwrap();
    for (index, decl) in facts.decls.iter().enumerate() {
        let (first, last) =
            (lines.utf8(decl.extent.start).line + 1, lines.utf8(decl.extent.end).line + 1);
        let name = decl.name_span.of(&text).trim_matches(['"', '\'']);
        // The class of top-level statements has a name that is not in the code.
        assert!(name == decl.name || name.is_empty() && decl.name == "Program");
        writeln!(
            out,
            "  {first:>3}-{last:<3} {:<20} {}{}",
            format!("{:?}", decl.kind),
            key(&facts, Some(index as u32)),
            if decl.is_partial { " (partial)" } else { "" }
        )
        .unwrap();
        if !decl.signature.is_empty() {
            writeln!(out, "          {}", decl.signature).unwrap();
        }
    }
    writeln!(out, "\nreferences").unwrap();
    for site in &facts.sites {
        let LineCol { line, col } = lines.utf8(site.span.start);
        let place = format!("{}:{}", line + 1, col + 1);
        let kind = format!("{:?}", site.kind);
        let module = facts.module_of(site, &text).filter(|_| site.kind == RefKind::Import);
        writeln!(
            out,
            "  {place:<7}{kind:<12} {:<20} in {}{}",
            site.span.of(&text),
            key(&facts, site.owner),
            module.map(|module| format!(" from {}", module.of(&text))).unwrap_or_default()
        )
        .unwrap();
    }
    out
}

#[test]
fn rust() {
    insta::assert_snapshot!(describe("rust.rs"));
}

#[test]
fn typescript() {
    insta::assert_snapshot!(describe("typescript.ts"));
}

#[test]
fn tsx() {
    insta::assert_snapshot!(describe("component.tsx"));
}

#[test]
fn javascript() {
    insta::assert_snapshot!(describe("javascript.js"));
}

#[test]
fn python() {
    insta::assert_snapshot!(describe("python.py"));
}

#[test]
fn csharp() {
    insta::assert_snapshot!(describe("csharp.cs"));
}

#[test]
fn csharp_outside_of_types() {
    insta::assert_snapshot!(describe("toplevel.cs"));
}

#[test]
fn vue() {
    insta::assert_snapshot!(describe("component.vue"));
}

#[test]
fn vue_with_options() {
    insta::assert_snapshot!(describe("options.vue"));
}

#[test]
fn picks_a_grammar_by_extension() {
    assert_eq!(Grammar::for_path("src/app.test.tsx"), Some(Grammar::Tsx));
    assert_eq!(Grammar::for_path("types.d.ts"), Some(Grammar::TypeScript));
    assert_eq!(Grammar::for_path("App.vue"), Some(Grammar::Vue));
    assert_eq!(Grammar::for_path("Program.cs"), Some(Grammar::CSharp));
    assert_eq!(Grammar::for_path("Makefile"), None);
    assert_eq!(Grammar::for_path("notes.md"), None);
}

/// Only the start of each is sure to be right, but no tag or loop may go on forever.
#[test]
fn broken_vue_files_end_somewhere() {
    let cases = [
        ("<template><Foo", 1),
        ("<template><Foo a=\"b", 1),
        ("<template><Foo />{{ f()", 1),
        ("<template><Foo /><!-- ", 1),
        ("<template><Foo =a [ />", 1),
        ("<template><Foo /></templat", 1),
        ("<script>f()", 0),
        ("<template", 0),
        ("<", 0),
    ];
    for (text, components) in cases {
        let facts = extract(Grammar::Vue, text);
        let renders = facts.sites.iter().filter(|site| site.kind == RefKind::Render).count();
        assert_eq!(renders, components, "{text}");
        assert_eq!(facts.has_errors, text.len() > 1, "{text}");
    }
    // Not broken, only unusual.
    let odd = "<template><p a / b=c d = 'e'>1 < 2 { 3 }</p></template><script src=\"./a.js\" />";
    assert!(!extract(Grammar::Vue, odd).has_errors);
}

/// Marked with `*` is what refers to something that may be on the map, or implements it. All other
/// names in expressions are local.
#[test]
fn local_names_are_no_references() {
    let cases = [
        "const size = 1; const twice = () => *size * 2;",
        "function f(a, [b], { *c, *d: e, *g = *size }, ...h) { return [a, b, c, *d, e, g, h]; }",
        "const f = item => { item; *other; }",
        "function f() { size = 1; { let size; size; } { var size; } }",
        "function f() { for (var size of *list) {} size; }",
        "function f() { *size; { let size; size; } *size; }",
        "function f() { for (const [i] of *list) i; for (let j = 0; ; j++) j; *i; *j; }",
        "function f() { for (i of *list) *i; [i, j] = [*j, *i]; }",
        "try { *risky(); } catch (error) { error; } finally { *error; }",
        "switch (*kind) { case 1: let size = 2; size; } *size;",
        // The object gets a value, even if nobody else can see where that comes from.
        "function f(size, a) { *create({ *size, *width: size, [a]: 1 }); }",
        // Only the first name of these can be a local one.
        "function f(a) { a.*b.*c(); a[*b]; a.*b = 1; a++; delete a.*b; }",
        // A function has a block, also if it is inside another one.
        "function f(run) { { function run() {} *run; } run; }",
        "function f(run) { { const all = { *run() {} }; run; } }",
        "function f() { const run = () => {}; run(); *start(run); }",
        // To export something is not to use it.
        "const size = 1; export { size }; export default size;",
    ];
    for marked in cases {
        let mut text = String::new();
        let mut expected = Vec::new();
        for part in marked.split_inclusive('*') {
            text.push_str(part.trim_end_matches('*'));
            // A star before a space multiplies.
            let rest = &marked[part.as_ptr() as usize + part.len() - marked.as_ptr() as usize..];
            if rest.starts_with(' ') {
                text.push('*');
            } else if part.ends_with('*') {
                expected.push(text.len() as u32);
            }
        }
        for grammar in [Grammar::JavaScript, Grammar::TypeScript, Grammar::Tsx] {
            let facts = extract(grammar, &text);
            assert!(!facts.has_errors, "{text}");
            let sites: Vec<u32> = facts.sites.iter().map(|site| site.span.start).collect();
            assert_eq!(sites, expected, "{grammar:?}: {text}");
        }
    }
}

#[test]
fn broken_code_still_yields_facts() {
    let facts = extract(Grammar::Rust, "fn whole() { a(); }\nfn broken( {\nstruct S;\n");
    assert!(facts.has_errors);
    assert_eq!(facts.decls[0].name, "whole");
    assert_eq!(facts.sites.len(), 1);
}
