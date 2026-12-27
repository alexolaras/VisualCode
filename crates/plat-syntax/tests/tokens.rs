//! Snapshots of the colors in one representative file per grammar.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

use plat_syntax::{Grammar, SourceFile, Token};

/// The code, with a letter for each token below it.
fn describe(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/syntax").join(name);
    let source =
        SourceFile::parse(Grammar::for_path(name).unwrap(), fs::read_to_string(path).unwrap());
    let mut letters = vec![' '; source.text.len()];
    let mut end = 0;
    for (span, token) in source.tokens() {
        assert!(span.start >= end && !span.is_empty(), "{span:?} overlaps or is out of order");
        end = span.end;
        letters[span.start as usize..end as usize].fill(match token {
            Token::Comment => 'c',
            Token::Keyword => 'k',
            Token::Type => 't',
            Token::Function => 'f',
            Token::String => 's',
            Token::Number => 'n',
        });
    }
    let mut out = String::new();
    let mut start = 0;
    for line in source.text.split_inclusive('\n') {
        let below: String = letters[start..start + line.len()].iter().collect();
        start += line.len();
        out += &format!("{}\n", line.trim_end());
        if !below.trim().is_empty() {
            out += &format!("{}\n", below.trim_end());
        }
    }
    out
}

#[test]
fn every_grammar_has_colors() {
    let files = [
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
    for file in files {
        insta::assert_snapshot!(file, describe(file));
    }
}
