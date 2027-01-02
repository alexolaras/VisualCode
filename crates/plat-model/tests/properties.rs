//! Properties that the rest of the system relies on, checked on random input.

#![allow(clippy::unwrap_used)]

use plat_model::{DescKind, Descriptor, H128, LangId, LineCol, LineIndex, SymbolKey};
use proptest::prelude::*;

fn lang() -> impl Strategy<Value = LangId> {
    prop::sample::select(vec![LangId::Rust, LangId::TypeScript, LangId::Python, LangId::CSharp])
}

/// Ordinary identifiers, plus names made of the characters the text form uses itself.
fn name() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => "[a-zA-Z_$][a-zA-Z0-9_$-]{0,12}",
        2 => "[`/#().=!~\\[\\]+: a-z]{0,8}",
        1 => any::<String>(),
    ]
}

fn descriptor() -> impl Strategy<Value = Descriptor> {
    let kind = prop_oneof![
        Just(DescKind::Module),
        Just(DescKind::Type),
        Just(DescKind::ImplOf),
        Just(DescKind::Callable),
        Just(DescKind::Field),
        Just(DescKind::Value),
        Just(DescKind::Macro),
        Just(DescKind::Group),
    ];
    (kind, name()).prop_map(|(kind, name)| Descriptor { kind, name: name.into() })
}

fn key() -> impl Strategy<Value = SymbolKey> {
    (lang(), name(), prop::collection::vec(descriptor(), 0..6), any::<u16>()).prop_map(
        |(lang, package, path, dup)| SymbolKey { lang, package: package.into(), path, dup },
    )
}

/// Text with many line breaks of every kind and characters of every width.
fn text() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            Just("\n"),
            Just("\r\n"),
            Just("\r"),
            Just("a"),
            Just("é"),
            Just("→"),
            Just("🦀")
        ],
        0..40,
    )
    .prop_map(|parts| parts.concat())
}

proptest! {
    #[test]
    fn key_text_round_trips(key in key()) {
        let text = key.to_string();
        prop_assert_eq!(text.parse::<SymbolKey>(), Ok(key), "{}", text);
    }

    #[test]
    fn source_hash_ignores_line_ending_style(lines in prop::collection::vec("[^\r\n]{0,10}", 0..10)) {
        prop_assert_eq!(
            H128::of_source(lines.join("\n").as_bytes()),
            H128::of_source(lines.join("\r\n").as_bytes())
        );
    }

    #[test]
    fn source_hash_sees_every_other_change(a in text(), b in text()) {
        let same = a.replace("\r\n", "\n") == b.replace("\r\n", "\n");
        prop_assert_eq!(H128::of_source(a.as_bytes()) == H128::of_source(b.as_bytes()), same);
    }

    #[test]
    fn positions_round_trip(text in text()) {
        let index = LineIndex::new(&text);
        for (offset, _) in text.char_indices().chain([(text.len(), ' ')]) {
            // The gap inside `\r\n` belongs to no column.
            if text[..offset].ends_with('\r') && text[offset..].starts_with('\n') {
                continue;
            }
            let offset = offset as u32;
            prop_assert_eq!(index.offset_of_utf8(&text, index.utf8(offset)), offset);
            prop_assert_eq!(index.offset_of_utf16(&text, index.utf16(&text, offset)), offset);
        }
    }

    /// Servers may send positions that do not exist in our copy of the file.
    #[test]
    fn any_position_maps_to_a_character_boundary(text in text(), line in 0..50u32, col in 0..50u32) {
        let index = LineIndex::new(&text);
        let offset = index.offset_of_utf16(&text, LineCol { line, col });
        prop_assert!(text.is_char_boundary(offset as usize));
    }
}

proptest! {
    // Most random text is not a key at all, so this one needs more attempts.
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    /// Only one spelling per key is accepted, so text can stand in for the key in storage.
    #[test]
    fn accepted_key_text_is_canonical(
        package in "[a`]{1,4}",
        path in "([a`]{1,4}(/|#|\\(\\)\\.|\\.|=|!)|\\[[a`]{1,4}\\]){0,2}",
        dup in "(\\+[01]{1,2})?",
    ) {
        let text = format!("rust:{package}:{path}{dup}");
        if let Ok(key) = text.parse::<SymbolKey>() {
            prop_assert_eq!(key.to_string(), text);
        }
    }
}

#[test]
fn key_text_is_readable() {
    let key: SymbolKey = "rust:grep-searcher:searcher/Searcher#[Drop]drop().".parse().unwrap();
    assert_eq!(key.package, "grep-searcher");
    let kinds: Vec<_> = key.path.iter().map(|d| (d.kind, d.name.as_str())).collect();
    assert_eq!(
        kinds,
        [
            (DescKind::Module, "searcher"),
            (DescKind::Type, "Searcher"),
            (DescKind::ImplOf, "Drop"),
            (DescKind::Callable, "drop"),
        ]
    );
    let scoped =
        SymbolKey { lang: LangId::TypeScript, package: "@scope/pkg".into(), path: vec![], dup: 2 };
    assert_eq!(scoped.to_string(), "typescript:`@scope/pkg`:+2");
}

#[test]
fn bad_key_text_reports_where() {
    let error = "rust:pkg:name".parse::<SymbolKey>().unwrap_err();
    assert_eq!(error.to_string(), "invalid symbol key: expected a descriptor suffix at byte 13");
    for bad in [
        "",
        "go:x:",
        "rust",
        "rust:x",
        "rust:x:a().+0",
        "rust:x:a().+01",
        "rust:x:a().+99999",
        "rust:x:`a",
        "rust:`x`:",
    ] {
        assert!(bad.parse::<SymbolKey>().is_err(), "{bad:?} should be rejected");
    }
}
