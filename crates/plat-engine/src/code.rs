use std::collections::{BTreeMap, HashMap};

use plat_lsp::RelPath;
use plat_model::{LineCol, LineIndex, NodeId, Span};
use plat_syntax::{SourceFile, Token};
use rayon::prelude::*;

use crate::{Folder, Graph};

/// Longer excerpts end with `…`. That is some 6,000 lines, or a file that a program has written.
const LONGEST: usize = 200_000;

/// Some lines of a file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Excerpt {
    pub file: RelPath,
    /// The number of its first line, counted from 1.
    pub line: u32,
    /// Its text, without the indentation that all lines have in common. Every line break is a single
    /// `\n`.
    pub pieces: Vec<Piece>,
}

/// Some code that all has the same color.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Piece {
    pub token: Option<Token>,
    pub text: String,
}

/// A place in a file, counted from 1 like in an editor.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Position {
    pub file: RelPath,
    pub line: u32,
    /// In UTF-16 units, so a tab is only one.
    pub column: u32,
}

/// Where the names of a block are, or the beginning of a file. A block has one for each file that
/// a part of it is in, with the main part first.
///
/// Packages, folders, namespaces and groups have none.
pub(crate) fn positions(folder: &Folder, graph: &Graph, id: NodeId) -> Vec<Position> {
    let origins = graph.origins().filter(|&(origin, ..)| origin == id);
    let position = |(_, file, decl): (_, &RelPath, Option<u32>)| {
        let SourceFile { text, lines, facts, .. } = &*folder.sources[file];
        let start = decl.map_or(0, |decl| facts.decls[decl as usize].name_span.start);
        let LineCol { line, col } = lines.utf16(text, start);
        Position { file: file.clone(), line: line + 1, column: col + 1 }
    };
    let mut positions: Vec<Position> = origins.map(position).collect();
    positions.sort();
    // All overloads of a function are in the same file.
    positions.dedup_by(|next, first| next.file == first.file);
    // People call the others something like `Order.Lines.cs`.
    positions.sort_by_key(|position| position.file.as_str().len());
    positions
}

/// The code of some blocks, as it was when the folder was read. A block can have several excerpts,
/// such as the overloads of a function or the parts of a C# class.
///
/// Packages, folders, namespaces and groups have none.
pub(crate) fn code(folder: &Folder, graph: &Graph, ids: &[NodeId]) -> Vec<Vec<Excerpt>> {
    let position: HashMap<NodeId, usize> = ids.iter().copied().zip(0..).collect();
    let mut wanted: BTreeMap<&RelPath, Vec<(usize, Span)>> = BTreeMap::new();
    for (id, file, decl) in graph.origins() {
        if let Some(&position) = position.get(&id) {
            let source = &folder.sources[file];
            let all = Span::new(0, source.text.len() as u32);
            let span = decl.map_or(all, |decl| source.facts.decls[decl as usize].extent);
            wanted.entry(file).or_default().push((position, span));
        }
    }
    let excerpts = |(file, spans): (&RelPath, Vec<(usize, Span)>)| -> Vec<(usize, Excerpt)> {
        let source = &folder.sources[file];
        // Blocks next to each other are often from the same file, so this pays off for all of them.
        let tokens = source.tokens();
        let excerpt = |(position, span)| {
            let (line, pieces) = cut(source, &tokens, span)?;
            Some((position, Excerpt { file: file.clone(), line, pieces }))
        };
        spans.into_iter().filter_map(excerpt).collect()
    };
    let excerpts: Vec<_> = wanted.into_par_iter().map(excerpts).collect();
    let mut code = vec![Vec::new(); ids.len()];
    for (position, excerpt) in excerpts.into_iter().flatten() {
        code[position].push(excerpt);
    }
    code
}

/// Cuts some code into pieces of one color each. Also returns the number of its first line. `None`
/// if there is only whitespace.
fn cut(
    SourceFile { text, lines, .. }: &SourceFile,
    tokens: &[(Span, Token)],
    span: Span,
) -> Option<(u32, Vec<Piece>)> {
    let code = span.of(text);
    let start = span.end - code.trim_start().len() as u32;
    let code = &code[..code.floor_char_boundary(LONGEST)];
    let end = span.start + code.trim_end().len() as u32;
    if start >= end {
        return None;
    }
    let (first, last) = (lines.utf8(start).line, lines.utf8(end - 1).line);
    // Something else can come before it on the same line, as in `const a = 1, b = 2`. Otherwise
    // the first line needs its indentation, to be compared with the others.
    let line_start = lines.line(text, first).start;
    let is_alone = Span::new(line_start, start).of(text).trim().is_empty();
    let start = if is_alone { line_start } else { start };
    let indented = if is_alone { first } else { first + 1 };
    let indentation = common_indentation(text, lines, indented..=last);

    let mut pieces: Vec<Piece> = Vec::new();
    let mut add = |token: Option<Token>, code: &str| match pieces.last_mut() {
        _ if code.is_empty() => {}
        // Nobody sees the color of a line break.
        Some(last) if last.token == token || code == "\n" => last.text.push_str(code),
        _ => pieces.push(Piece { token, text: code.into() }),
    };
    let mut tokens = tokens[tokens.partition_point(|(token, _)| token.end <= start)..].iter();
    let mut token = tokens.next();
    for line in first..=last {
        if line > first {
            add(None, "\n");
        }
        let Span { start: from, end: to } = lines.line(text, line);
        let from = if line >= indented { from + indentation } else { from }.max(start);
        let to = to.min(end);
        // Empty lines may have less indentation.
        let mut at = from.min(to);
        while let Some(&(span, color)) = token.filter(|(span, _)| span.start < to) {
            let (from, until) = (span.start.clamp(at, to), span.end.clamp(at, to));
            add(None, Span::new(at, from).of(text));
            add(Some(color), Span::new(from, until).of(text));
            at = until;
            // Some go on in the next line.
            if span.end > to {
                break;
            }
            token = tokens.next();
        }
        add(None, Span::new(at, to).of(text));
    }
    if code.len() < span.len() as usize {
        add(None, "…");
    }
    Some((first + 1, pieces))
}

/// The length of the whitespace that all of these lines begin with, except for empty ones.
fn common_indentation(
    text: &str,
    lines: &LineIndex,
    numbers: std::ops::RangeInclusive<u32>,
) -> u32 {
    let mut common: Option<&str> = None;
    for number in numbers {
        let line = lines.line(text, number).of(text);
        let code = line.trim_start_matches([' ', '\t']);
        if code.trim().is_empty() {
            continue;
        }
        let here = &line[..line.len() - code.len()];
        let before = common.unwrap_or(here);
        let same = before.bytes().zip(here.bytes()).take_while(|(a, b)| a == b).count();
        common = Some(&here[..same]);
    }
    common.map_or(0, |common| common.len() as u32)
}

#[cfg(test)]
mod tests {
    use plat_syntax::Grammar;

    use super::*;

    /// Cuts out the part between `«` and `»`. In the result, `<` and `>` are around everything that
    /// has a color.
    fn cut_out(code: &str) -> (u32, String) {
        let start = code.find('«').unwrap() as u32;
        let code = code.replacen('«', "", 1);
        let end = code.find('»').unwrap() as u32;
        let source = SourceFile::parse(Grammar::TypeScript, code.replacen('»', "", 1));
        let (line, pieces) = cut(&source, &source.tokens(), Span::new(start, end)).unwrap();
        let show = |Piece { token, text }: Piece| match token {
            Some(_) => {
                let shown = text.trim_end_matches('\n');
                format!("<{shown}>{}", &text[shown.len()..])
            }
            None => text,
        };
        (line, pieces.into_iter().map(show).collect())
    }

    #[test]
    fn code_loses_the_indentation_of_its_surroundings() {
        let code =
            "class A {\n\n    «/** One.\n     * Two. */\n    f() {\n\n      return 1;\n    }»\n}";
        let expected = "</** One.\n * Two. */>\n<f>() {\n\n  <return> <1>;\n}";
        assert_eq!(cut_out(code), (3, expected.into()));

        // Tabs and spaces are not the same.
        assert_eq!(cut_out("\t  «a(\n\t\tb)»").1, "  <a>(\n\tb)");
        // The lines of a text count as well, so that all lines stay where they are to each other.
        assert_eq!(cut_out("  «f(`\n x`)»").1, " <f>(<`\nx`>)");
        assert_eq!(cut_out("  «f(`\nx`)»").1, "  <f>(<`\nx`>)");
    }

    #[test]
    fn code_can_begin_and_end_in_the_middle_of_a_line() {
        assert_eq!(
            cut_out("const a = 1, «b = () => {\n    c();\n  }», d;"),
            (1, "<b> = () => {\n  <c>();\n}".into())
        );
        assert_eq!(cut_out("\n\nlet a = `one «two` + 3» + 4;"), (3, "<two`> + <3>".into()));
    }

    #[test]
    fn line_breaks_are_the_same_on_every_system() {
        let expected = "<const> a = <1>;\n<// b>\n\nc;";
        for end in ["\n", "\r\n", "\r"] {
            let code = ["", "«const a = 1;  ", "// b", "  ", "c;", "", "»"].join(end);
            let (line, code) = cut_out(&code);
            assert_eq!((line, code.replace("  \n", "\n").as_str()), (2, expected), "{end:?}");
        }
    }

    #[test]
    fn very_long_code_is_cut_off() {
        for code in ["// ä\n".repeat(40_000), format!("'{}'", "ä".repeat(110_000))] {
            let source = SourceFile::parse(Grammar::TypeScript, code);
            let all = Span::new(0, source.text.len() as u32);
            let (_, pieces) = cut(&source, &source.tokens(), all).unwrap();
            let code: String = pieces.into_iter().map(|piece| piece.text).collect();
            let code = code.strip_suffix('…').unwrap();
            assert!(source.text.starts_with(code) && (199_990..=LONGEST).contains(&code.len()));
        }
    }

    #[test]
    fn a_file_with_nothing_in_it_has_no_code() {
        let source = SourceFile::parse(Grammar::TypeScript, " \n\n".into());
        assert_eq!(cut(&source, &source.tokens(), Span::new(0, 3)), None);
    }
}
