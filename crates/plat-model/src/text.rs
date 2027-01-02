/// A half-open range of byte offsets in one file.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn new(start: u32, end: u32) -> Self {
        debug_assert!(start <= end, "span {start}..{end} is reversed");
        Span { start, end }
    }

    pub fn len(self) -> u32 {
        self.end - self.start
    }

    pub fn is_empty(self) -> bool {
        self.start == self.end
    }

    pub fn contains(self, offset: u32) -> bool {
        self.start <= offset && offset < self.end
    }

    pub fn encloses(self, other: Span) -> bool {
        self.start <= other.start && other.end <= self.end
    }

    pub fn of(self, text: &str) -> &str {
        &text[self.start as usize..self.end as usize]
    }
}

impl std::fmt::Debug for Span {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}..{}", self.start, self.end)
    }
}

/// A zero-based line and column. The method that made it says what the column counts.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct LineCol {
    pub line: u32,
    pub col: u32,
}

/// Converts between byte offsets and line/column positions.
///
/// Tree-sitter counts bytes, the Language Server Protocol counts UTF-16 units,
/// and SCIP uses either, so every crossing goes through here.
#[derive(Clone, Debug)]
pub struct LineIndex {
    /// Byte offset at which each line starts.
    starts: Vec<u32>,
}

impl LineIndex {
    /// # Panics
    /// If the text is 4 GiB or larger. Callers skip such files long before.
    pub fn new(text: &str) -> Self {
        let bytes = text.as_bytes();
        assert!(u32::try_from(bytes.len()).is_ok(), "source files must be smaller than 4 GiB");
        let mut starts = vec![0];
        for i in memchr::memchr2_iter(b'\r', b'\n', bytes) {
            // `\r\n` ends one line, not two.
            if bytes[i] == b'\n' || bytes.get(i + 1) != Some(&b'\n') {
                starts.push(i as u32 + 1);
            }
        }
        LineIndex { starts }
    }

    pub fn line_count(&self) -> u32 {
        self.starts.len() as u32
    }

    /// The position of a byte offset, with the column in bytes.
    pub fn utf8(&self, offset: u32) -> LineCol {
        let line = self.starts.partition_point(|&start| start <= offset) - 1;
        LineCol { line: line as u32, col: offset - self.starts[line] }
    }

    /// The position of a byte offset, with the column in UTF-16 units.
    pub fn utf16(&self, text: &str, offset: u32) -> LineCol {
        let LineCol { line, col } = self.utf8(offset);
        let before = Span::new(offset - col, offset).of(text);
        let col = if before.is_ascii() { col } else { before.encode_utf16().count() as u32 };
        LineCol { line, col }
    }

    /// The byte offset of a position whose column is in bytes.
    pub fn offset_of_utf8(&self, text: &str, at: LineCol) -> u32 {
        let line = self.line(text, at.line);
        (line.start + at.col).min(line.end)
    }

    /// The byte offset of a position whose column is in UTF-16 units.
    ///
    /// As the protocol requires, a column past the end of the line means the
    /// end of the line. A line past the end of the file means the end of the file.
    pub fn offset_of_utf16(&self, text: &str, at: LineCol) -> u32 {
        let line = self.line(text, at.line);
        let content = line.of(text);
        if content.is_ascii() {
            return (line.start + at.col).min(line.end);
        }
        let mut units = 0;
        for (i, c) in content.char_indices() {
            units += c.len_utf16() as u32;
            if units > at.col {
                return line.start + i as u32;
            }
        }
        line.end
    }

    /// The extent of a line, without its terminator.
    pub fn line(&self, text: &str, line: u32) -> Span {
        let end_of_text = text.len() as u32;
        let Some(&start) = self.starts.get(line as usize) else {
            return Span::new(end_of_text, end_of_text);
        };
        let end = self.starts.get(line as usize + 1).copied().unwrap_or(end_of_text);
        let content = Span::new(start, end).of(text);
        let content = content.strip_suffix('\n').unwrap_or(content);
        let content = content.strip_suffix('\r').unwrap_or(content);
        Span::new(start, start + content.len() as u32)
    }
}
