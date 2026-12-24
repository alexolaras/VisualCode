//! Inner docs belong to the file, not to the first item.
use std::collections::{self, HashMap as Map, hash_map::{Entry, *}};
use crate::sink::Sink;
use super::*;

mod elsewhere;

/// A searcher.
///
/// Second paragraph.
#[derive(Clone, Debug)]
pub struct Searcher<'a, M: Matcher> {
    /// The matcher.
    matcher: M,
    pub(crate) lines: Vec<&'a str>, // not a doc comment
    seen: Map<String, usize>,
}

struct Pair(u8, u16);

pub enum Outcome<T> {
    Found(T),
    Missing { reason: String },
    Skipped = 3,
}

pub trait Matcher: Clone + std::fmt::Debug + Into<String> {
    type Error;
    const LIMIT: usize = 10;
    fn find(&self, text: &str) -> Option<usize>;
    fn is_match(&self, text: &str) -> bool {
        self.find(text).is_some()
    }
}

impl<'a, M: Matcher> Searcher<'a, M> {
    pub fn new(matcher: M) -> Self {
        let lines = Vec::<&str>::with_capacity(Self::guess());
        Searcher { matcher, lines, seen: Map::new() }
    }

    fn guess() -> usize {
        fn inner(x: usize) -> usize {
            x + 1
        }
        inner(M::LIMIT)
    }

    #[inline]
    async unsafe fn run(&mut self, sink: &mut dyn Sink) -> Result<(), M::Error> {
        self.lines.clear();
        self.count = 0;
        self.count += 1;
        assert_eq!(self.guess(), helper::<u8>(1), "{}", format!("{}", sink.name()));
        println!("{x}", x = if (true) { some_fn (2) } else { (3, 4).0 });
        Ok(())
    }
}

impl<M: Matcher> Drop for Searcher<'_, M> {
    fn drop(&mut self) {}
}

impl From<std::io::Error> for Outcome<Pair> {
    fn from(error: std::io::Error) -> Self {
        Outcome::Missing { reason: error.to_string() }
    }
}

impl From<fmt::Error> for Outcome<Pair> {
    fn from(_: fmt::Error) -> Self {
        crate::util::missing()
    }
}

macro_rules! twice {
    ($e:expr) => {
        ($e, template_call($e))
    };
}

static GLOBAL: usize = compute(1, 2);
const _: () = assert!(GLOBAL > 0);
type Alias<T> = Outcome<Vec<T>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn works() {
        twice!(helper(1));
    }
}
