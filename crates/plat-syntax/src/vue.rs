//! Vue components.
//!
//! A `.vue` file holds up to two scripts and a template. The scripts are ordinary TypeScript or
//! JavaScript. The template has code of its own, in attributes and between `{{ }}`.
//!
//! Finding that code takes a small scanner that follows the rules of Vue's own tokenizer. An
//! HTML grammar would stumble over `{{ a < b }}` and lose the tags after it.

use std::ops::Range;

use plat_model::{DeclHashes, H128, Hasher128, Name, RefKind, Span};

use crate::Grammar;
use crate::extract::{Alias, Decl, FUNCTION, FileFacts, Site, extract};
use crate::hashing::{feed_code, feed_prose};
use crate::tokens::{Token, add_tokens};

pub(crate) fn extract_component(text: &str) -> FileFacts {
    let mut scanner = Scanner { text, at: 0, broken: false };
    let blocks = scanner.blocks();
    let in_template = grammar_of_template(&blocks);

    let mut facts = FileFacts { has_errors: scanner.broken, ..FileFacts::default() };
    let mut whole = Hasher128::default();
    for block in blocks {
        match block {
            Block::Script { grammar, tag, code } => {
                let script = extract(grammar, &text[code.clone()]);
                // What a `generic` component is about is in there.
                whole.write_delimited(text[tag].as_bytes());
                whole.write(script.code.as_bytes());
                facts.append(script, code.start as u32);
            }
            Block::Template { extent, name, pieces } => {
                let owner = facts.decls.len() as u32;
                let body = facts.read_template(owner, &pieces, in_template, text);
                whole.write(body.as_bytes());
                // It becomes the function that renders the component.
                facts.decls.push(Decl {
                    kind: FUNCTION,
                    name: text[name.clone()].into(),
                    arity: 0,
                    signature: Name::default(),
                    is_partial: false,
                    parent: None,
                    impl_header: None,
                    extent: span(&extent),
                    name_span: span(&name),
                    hashes: DeclHashes { body, ..DeclHashes::EMPTY },
                });
            }
        }
    }
    facts.code = whole.finish();
    facts
}

/// Adds the tokens of a component. HTML has only tags and comments.
pub(crate) fn code_of_component(text: &str, tokens: &mut Vec<(Span, Token)>) {
    let blocks = Scanner { text, at: 0, broken: false }.blocks();
    let in_template = grammar_of_template(&blocks);
    for block in blocks {
        match block {
            Block::Script { grammar, code, .. } => {
                add_tokens(grammar, &text[code.clone()], code.start as u32, tokens);
            }
            Block::Template { name, pieces, .. } => {
                tokens.push((span(&name), Token::Type));
                for piece in pieces {
                    match piece {
                        Piece::Open(name) | Piece::Close(name) => {
                            tokens.push((span(&name), Token::Type));
                        }
                        Piece::Comment(range) => tokens.push((span(&range), Token::Comment)),
                        Piece::Text(_) => {}
                        Piece::Code { range, handler } => {
                            let (code, offset) = on_its_own(text, &range, handler);
                            add_tokens(in_template, &code, offset as u32, tokens);
                        }
                    }
                }
            }
        }
    }
}

/// The language that the code in a template is written in.
fn grammar_of_template(blocks: &[Block]) -> Grammar {
    let typed = blocks.iter().any(|block| {
        matches!(block, Block::Script { grammar: Grammar::TypeScript | Grammar::Tsx, .. })
    });
    if typed { Grammar::TypeScript } else { Grammar::JavaScript }
}

/// Some code from a template in a form that can be parsed, and where that would start in the file.
fn on_its_own(text: &str, range: &Range<usize>, handler: bool) -> (String, usize) {
    let code = &text[range.clone()];
    // `{ a: 1 }` is an object only where a statement cannot stand.
    if handler { (code.to_owned(), range.start) } else { (format!("({code}\n)"), range.start - 1) }
}

impl FileFacts {
    /// Adds what was found in the part of the file that starts at `offset`.
    fn append(&mut self, part: FileFacts, offset: u32) {
        let (first, first_site) = (self.decls.len() as u32, self.sites.len() as u32);
        let shift = |span: Span| Span::new(span.start + offset, span.end + offset);
        self.decls.extend(part.decls.into_iter().map(|decl| Decl {
            parent: decl.parent.map(|parent| parent + first),
            extent: shift(decl.extent),
            name_span: shift(decl.name_span),
            ..decl
        }));
        self.sites.extend(part.sites.into_iter().map(|site| Site {
            span: shift(site.span),
            owner: site.owner.map(|owner| owner + first),
            ..site
        }));
        self.aliases.extend(
            part.aliases
                .into_iter()
                .map(|alias| Alias { name: shift(alias.name), site: alias.site + first_site }),
        );
        self.modules.extend(part.modules.into_iter().map(shift));
        self.has_errors |= part.has_errors;
    }

    /// Collects the references in a template and returns its hash.
    fn read_template(
        &mut self,
        owner: u32,
        pieces: &[Piece],
        grammar: Grammar,
        text: &str,
    ) -> H128 {
        let mut hasher = Hasher128::default();
        let mut add = |kind, start: usize, length: usize| {
            let span = Span::new(start as u32, (start + length) as u32);
            self.sites.push(Site { kind, span, owner: Some(owner) });
        };
        for piece in pieces {
            match piece {
                Piece::Open(name) => {
                    let tag = &text[name.clone()];
                    hasher.write_delimited(b"<");
                    hasher.write_delimited(tag.as_bytes());
                    if is_component(tag) {
                        // In `<Menu.Item>`, the item is what gets rendered.
                        let item = tag.rfind('.').map_or(0, |dot| dot + 1);
                        add(RefKind::Render, name.start + item, tag.len() - item);
                    }
                }
                Piece::Close(name) => {
                    hasher.write_delimited(b"</");
                    hasher.write_delimited(text[name.clone()].as_bytes());
                }
                Piece::Comment(_) => {}
                Piece::Text(range) => {
                    hasher.write_delimited(b"");
                    feed_prose(&text[range.clone()], &mut hasher);
                }
                Piece::Code { range, handler } => {
                    hasher.write_delimited(b"{{");
                    let (code, offset) = on_its_own(text, range, *handler);
                    let facts = extract(grammar, &code);
                    self.has_errors |= facts.has_errors;
                    // `@click="save"` calls it just like `@click="save()"` does.
                    let called = last_name(&code).filter(|_| *handler);
                    for site in facts.sites {
                        let (start, length) = (site.span.start as usize, site.span.len() as usize);
                        let is_called = called.as_ref().is_some_and(|name| name.start == start);
                        let kind = if is_called { RefKind::Call } else { site.kind };
                        add(kind, offset + start, length);
                    }
                    feed_code(grammar, &code, &mut hasher);
                }
            }
        }
        hasher.finish()
    }
}

enum Block {
    Script {
        grammar: Grammar,
        /// The one that opens it.
        tag: Range<usize>,
        code: Range<usize>,
    },
    Template {
        extent: Range<usize>,
        name: Range<usize>,
        pieces: Vec<Piece>,
    },
}

/// Something in a template, in source order.
enum Piece {
    /// The name of a tag that opens an element.
    Open(Range<usize>),
    /// The name of a tag that closes one. `<br />` does both.
    Close(Range<usize>),
    /// Anything to be read word by word: text, attribute names and plain values.
    Text(Range<usize>),
    Comment(Range<usize>),
    /// An expression, or for an event also statements.
    Code {
        range: Range<usize>,
        handler: bool,
    },
}

struct Tag {
    name: Range<usize>,
    /// Name and value.
    attributes: Vec<(Range<usize>, Option<Range<usize>>)>,
    self_closing: bool,
}

struct Scanner<'a> {
    text: &'a str,
    at: usize,
    /// Something was opened and never closed.
    broken: bool,
}

impl<'a> Scanner<'a> {
    fn blocks(&mut self) -> Vec<Block> {
        let mut blocks = Vec::new();
        while let Some(skipped) = self.rest().find('<') {
            self.at += skipped;
            let start = self.at;
            if self.eat("<!--") {
                self.until("-->");
                continue;
            }
            self.at += 1;
            if !self.rest().starts_with(|c: char| c.is_ascii_alphabetic()) {
                continue;
            }
            let tag = self.tag();
            if tag.self_closing {
                continue;
            }
            let name = &self.text[tag.name.clone()];
            let lang = tag.attributes.iter().find(|(name, _)| &self.text[name.clone()] == "lang");
            let lang = lang.and_then(|(_, value)| value.clone()).map(|value| &self.text[value]);
            if name == "template" && lang.is_none_or(|lang| lang == "html") {
                let pieces = self.template(&tag);
                blocks.push(Block::Template { extent: start..self.at, name: tag.name, pieces });
                continue;
            }
            // Everything else is opaque up to its closing tag.
            let tag = start..self.at;
            let code = self.raw(name);
            let grammar = match lang.unwrap_or("js") {
                "ts" => Grammar::TypeScript,
                "tsx" => Grammar::Tsx,
                "js" | "jsx" => Grammar::JavaScript,
                _ => continue,
            };
            if name == "script" {
                blocks.push(Block::Script { grammar, tag, code });
            }
        }
        blocks
    }

    /// The contents of a template whose opening tag has been read.
    fn template(&mut self, opening: &Tag) -> Vec<Piece> {
        let mut pieces = Vec::new();
        self.attributes(opening, &mut pieces);
        let mut depth = 1;
        while depth > 0 {
            let words = self.words();
            let end = words.end;
            if !self.text[words.clone()].trim().is_empty() {
                pieces.push(Piece::Text(words));
            }
            if self.eat("{{") {
                let range = self.until("}}");
                self.code(range, false, &mut pieces);
            } else if self.eat("<!--") {
                self.until("-->");
                pieces.push(Piece::Comment(end..self.at));
            } else if self.eat("</") {
                let name = self.take_while(|byte| !ends_name(byte));
                self.until(">");
                depth -= u32::from(&self.text[name.clone()] == "template");
                pieces.push(Piece::Close(name));
            } else if self.eat("<") {
                if !self.rest().starts_with(|c: char| c.is_ascii_alphabetic()) {
                    pieces.push(Piece::Text(self.at - 1..self.at));
                    continue;
                }
                let tag = self.tag();
                pieces.push(Piece::Open(tag.name.clone()));
                self.attributes(&tag, &mut pieces);
                if tag.self_closing {
                    pieces.push(Piece::Close(tag.name));
                } else {
                    depth += u32::from(&self.text[tag.name] == "template");
                }
            } else {
                self.broken = true;
                break;
            }
        }
        pieces
    }

    fn attributes(&self, tag: &Tag, pieces: &mut Vec<Piece>) {
        for (name, value) in &tag.attributes {
            pieces.push(Piece::Text(name.clone()));
            let Some(value) = value.clone() else { continue };
            let name = &self.text[name.clone()];
            if name.starts_with('@') || name.starts_with("v-on:") {
                self.code(value, true, pieces);
            } else if name.starts_with('#') || name.starts_with("v-slot") {
                // The parameters of a slot.
                pieces.push(Piece::Text(value));
            } else if name == "v-for" {
                let source = list_in_v_for(&self.text[value.clone()]);
                pieces.push(Piece::Text(value.start..value.start + source));
                self.code(value.start + source..value.end, false, pieces);
            } else if name.starts_with([':', '.']) || name.starts_with("v-") {
                self.code(value, false, pieces);
            } else {
                pieces.push(Piece::Text(value));
            }
        }
    }

    fn code(&self, range: Range<usize>, handler: bool, pieces: &mut Vec<Piece>) {
        if !self.text[range.clone()].trim().is_empty() {
            pieces.push(Piece::Code { range, handler });
        }
    }

    /// The rest of an opening tag, from its name on.
    fn tag(&mut self) -> Tag {
        let name = self.take_while(|byte| !ends_name(byte));
        let mut attributes = Vec::new();
        loop {
            self.take_while(|byte| byte.is_ascii_whitespace());
            let self_closing = self.eat("/>");
            if self_closing || self.eat(">") {
                return Tag { name, attributes, self_closing };
            }
            if self.rest().is_empty() {
                self.broken = true;
                return Tag { name, attributes, self_closing };
            }
            if !self.eat("/") {
                attributes.push(self.attribute());
            }
        }
    }

    fn attribute(&mut self) -> (Range<usize>, Option<Range<usize>>) {
        let start = self.at;
        // Whatever it is, the first character belongs to the name.
        self.at += self.rest().chars().next().map_or(0, char::len_utf8);
        loop {
            self.take_while(|byte| !ends_name(byte) && !matches!(byte, b'=' | b'['));
            // As in `:[name]="value"`, where the name is an expression.
            if !self.eat("[") {
                break;
            }
            self.until("]");
        }
        let name = start..self.at;
        self.take_while(|byte| byte.is_ascii_whitespace());
        if !self.eat("=") {
            return (name, None);
        }
        self.take_while(|byte| byte.is_ascii_whitespace());
        let value = if self.eat("\"") {
            self.until("\"")
        } else if self.eat("'") {
            self.until("'")
        } else {
            self.take_while(|byte| !byte.is_ascii_whitespace() && byte != b'>')
        };
        (name, Some(value))
    }

    /// The text up to the next tag or `{{`.
    fn words(&mut self) -> Range<usize> {
        let (start, bytes) = (self.at, self.text.as_bytes());
        while self.at < bytes.len()
            && bytes[self.at] != b'<'
            && !bytes[self.at..].starts_with(b"{{")
        {
            self.at += 1;
        }
        start..self.at
    }

    /// The text up to the closing tag, which is skipped as well.
    fn raw(&mut self, name: &str) -> Range<usize> {
        let start = self.at;
        loop {
            let end = self.until("</").end;
            if self.broken {
                return start..end;
            }
            if self.eat(name) && self.rest().bytes().next().is_none_or(ends_name) {
                self.until(">");
                return start..end;
            }
        }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.at += token.len();
        }
        found
    }

    /// Everything up to `end`, which is skipped as well.
    fn until(&mut self, end: &str) -> Range<usize> {
        let start = self.at;
        match self.rest().find(end) {
            Some(length) => {
                self.at += length + end.len();
                start..start + length
            }
            None => {
                self.broken = true;
                self.at = self.text.len();
                start..self.at
            }
        }
    }

    fn take_while(&mut self, keep: impl Fn(u8) -> bool) -> Range<usize> {
        let start = self.at;
        self.at += self.rest().bytes().take_while(|&byte| keep(byte)).count();
        start..self.at
    }
}

fn ends_name(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'/' | b'>')
}

/// Whether a tag stands for a component. Vue's style guide asks for more than one word, which
/// tells them from HTML elements. SVG has names such as `linearGradient`.
fn is_component(tag: &str) -> bool {
    tag.starts_with(|c: char| c.is_ascii_uppercase()) || tag.contains(['-', '.'])
}

/// Where the list starts in `(item, index) in list`.
fn list_in_v_for(value: &str) -> usize {
    let mut at = 0;
    for word in value.split_inclusive(|c: char| c.is_whitespace()) {
        let is_first = at == 0;
        at += word.len();
        if !is_first && matches!(word.trim_end(), "in" | "of") {
            return at;
        }
    }
    0
}

/// The last name if the code is nothing but a path to something: `save`, `form.save`.
fn last_name(code: &str) -> Option<Range<usize>> {
    let is_letter = |c: char| c.is_alphabetic() || matches!(c, '_' | '$');
    let is_name = |name: &str| {
        name.starts_with(is_letter) && name.chars().all(|c| is_letter(c) || c.is_numeric())
    };
    let mut names = code.trim().rsplit('.');
    let last = names.next().filter(|name| is_name(name))?;
    // As in `form?.save`.
    let is_path = names.all(|name| is_name(name.strip_suffix('?').unwrap_or(name)));
    let end = code.trim_end().len();
    is_path.then_some(end - last.len()..end)
}

fn span(range: &Range<usize>) -> Span {
    Span::new(range.start as u32, range.end as u32)
}
