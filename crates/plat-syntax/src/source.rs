use plat_model::{H128, LineIndex, Span};

use crate::tokens::{Token, tokens};
use crate::{FileFacts, Grammar, extract};

/// A parsed file, with all it takes to translate between byte offsets,
/// line/column positions and declarations.
#[derive(Clone, Debug)]
pub struct SourceFile {
    pub grammar: Grammar,
    pub text: String,
    pub content: H128,
    pub lines: LineIndex,
    pub facts: FileFacts,
}

impl SourceFile {
    pub fn parse(grammar: Grammar, text: String) -> Self {
        SourceFile {
            grammar,
            content: H128::of_source(text.as_bytes()),
            lines: LineIndex::new(&text),
            facts: extract(grammar, &text),
            text,
        }
    }

    /// Everything in the file that gets a color, in source order. This parses it again, because
    /// syntax trees take up too much memory to keep them all.
    pub fn tokens(&self) -> Vec<(Span, Token)> {
        tokens(self.grammar, &self.text, &self.facts)
    }
}
