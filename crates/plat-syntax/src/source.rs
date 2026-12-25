use plat_model::{H128, LineIndex};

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
}
