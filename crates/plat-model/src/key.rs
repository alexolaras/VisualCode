use std::fmt;
use std::str::FromStr;

use smol_str::SmolStr;

/// An identifier as written in the source. Short names are stored inline.
pub type Name = SmolStr;

/// A family of files that share one symbol space.
///
/// JavaScript belongs to `TypeScript`, because the two import each other freely.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum LangId {
    Rust,
    TypeScript,
    Python,
    CSharp,
}

impl LangId {
    pub const ALL: [LangId; 4] = [LangId::Rust, LangId::TypeScript, LangId::Python, LangId::CSharp];

    pub fn as_str(self) -> &'static str {
        match self {
            LangId::Rust => "rust",
            LangId::TypeScript => "typescript",
            LangId::Python => "python",
            LangId::CSharp => "csharp",
        }
    }

    /// What people call it.
    pub fn title(self) -> &'static str {
        match self {
            LangId::Rust => "Rust",
            LangId::TypeScript => "TypeScript",
            LangId::Python => "Python",
            LangId::CSharp => "C#",
        }
    }
}

/// The permanent identity of a declaration.
///
/// It holds no line numbers or offsets, so it survives edits, restarts and
/// different machines. Saved positions, overlays and diffs all refer to it.
///
/// The text form is modelled on SCIP symbols, for example
/// `rust:grep-searcher:searcher/Searcher#[Drop]drop().`
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct SymbolKey {
    pub lang: LangId,
    pub package: Name,
    /// From the package root down to the declaration. Empty for the package itself.
    pub path: Vec<Descriptor>,
    /// Counts declarations that share everything above, such as overloads or
    /// `cfg` twins, in source order from zero.
    pub dup: u16,
}

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Descriptor {
    pub kind: DescKind,
    pub name: Name,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum DescKind {
    Module,
    Type,
    /// The trait that an `impl` block implements for the preceding type.
    ImplOf,
    Callable,
    Field,
    Value,
    Macro,
    /// Some of the blocks in the preceding container, put together for the map. The keys of those
    /// blocks do not mention it, because the code knows nothing about it.
    Group,
}

impl fmt::Display for SymbolKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:", self.lang.as_str())?;
        write_name(f, &self.package)?;
        f.write_str(":")?;
        for descriptor in &self.path {
            write!(f, "{descriptor}")?;
        }
        if self.dup > 0 {
            write!(f, "+{}", self.dup)?;
        }
        Ok(())
    }
}

impl fmt::Display for Descriptor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.kind == DescKind::ImplOf {
            f.write_str("[")?;
            write_name(f, &self.name)?;
            return f.write_str("]");
        }
        write_name(f, &self.name)?;
        f.write_str(match self.kind {
            DescKind::Module => "/",
            DescKind::Type => "#",
            DescKind::Callable => "().",
            DescKind::Field => ".",
            DescKind::Value => "=",
            DescKind::Macro => "!",
            DescKind::Group => "~",
            DescKind::ImplOf => unreachable!("handled above"),
        })
    }
}

/// Characters that need no quoting. Everything else puts the name in backticks.
fn is_plain(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '$')
}

fn needs_quotes(name: &str) -> bool {
    name.is_empty() || !name.chars().all(is_plain)
}

fn write_name(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    if needs_quotes(name) { write!(f, "`{}`", name.replace('`', "``")) } else { f.write_str(name) }
}

#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
#[error("invalid symbol key: expected {expected} at byte {at}")]
pub struct ParseKeyError {
    pub at: usize,
    pub expected: &'static str,
}

impl FromStr for SymbolKey {
    type Err = ParseKeyError;

    fn from_str(text: &str) -> Result<Self, ParseKeyError> {
        let mut parser = Parser { text, at: 0 };
        let lang = LangId::ALL
            .into_iter()
            .find(|lang| parser.eat(lang.as_str()))
            .ok_or(parser.expected("a language"))?;
        parser.expect(":", "`:` after the language")?;
        let package = parser.name()?;
        parser.expect(":", "`:` after the package")?;

        let mut path = Vec::new();
        while !matches!(parser.peek(), None | Some('+')) {
            path.push(parser.descriptor()?);
        }
        let dup = if parser.eat("+") { parser.dup()? } else { 0 };
        Ok(SymbolKey { lang, package, path, dup })
    }
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    fn expect(&mut self, token: &str, expected: &'static str) -> Result<(), ParseKeyError> {
        if self.eat(token) { Ok(()) } else { Err(self.expected(expected)) }
    }

    fn expected(&self, expected: &'static str) -> ParseKeyError {
        ParseKeyError { at: self.at, expected }
    }

    fn name(&mut self) -> Result<Name, ParseKeyError> {
        if !self.eat("`") {
            let rest = self.rest();
            let len = rest.find(|c| !is_plain(c)).unwrap_or(rest.len());
            if len == 0 {
                return Err(self.expected("a name"));
            }
            self.at += len;
            return Ok(rest[..len].into());
        }
        let mut name = String::new();
        loop {
            let rest = self.rest();
            let end = rest.find('`').ok_or(self.expected("a closing backtick"))?;
            name.push_str(&rest[..end]);
            self.at += end + 1;
            if !self.eat("`") {
                break;
            }
            name.push('`');
        }
        // Needless quotes would give one key two spellings.
        if needs_quotes(&name) {
            Ok(name.into())
        } else {
            Err(self.expected("a name that needs its quotes"))
        }
    }

    fn descriptor(&mut self) -> Result<Descriptor, ParseKeyError> {
        if self.eat("[") {
            let name = self.name()?;
            self.expect("]", "`]`")?;
            return Ok(Descriptor { kind: DescKind::ImplOf, name });
        }
        let name = self.name()?;
        let kind = [
            ("/", DescKind::Module),
            ("#", DescKind::Type),
            ("().", DescKind::Callable),
            (".", DescKind::Field),
            ("=", DescKind::Value),
            ("!", DescKind::Macro),
            ("~", DescKind::Group),
        ]
        .into_iter()
        .find_map(|(suffix, kind)| self.eat(suffix).then_some(kind))
        .ok_or(self.expected("a descriptor suffix"))?;
        Ok(Descriptor { kind, name })
    }

    fn dup(&mut self) -> Result<u16, ParseKeyError> {
        let digits = self.rest();
        // Only the canonical spelling is accepted, so that equal keys have equal text.
        match digits.parse() {
            Ok(dup) if dup > 0 && u16::to_string(&dup) == digits => Ok(dup),
            _ => Err(self.expected("a positive number")),
        }
    }
}
