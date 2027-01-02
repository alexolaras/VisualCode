//! Finds blocks by name.
//!
//! Only letters and digits count, so `geturl` finds `getURL` and `get_url`. Whoever types capitals
//! or underscores sees names with the same ones first.

use std::cmp::Reverse;
use std::ops::Range;

use plat_model::{Node, NodeId, NodeKind};

use crate::words::spell;
use crate::{Graph, Reference};

/// The blocks that fit a query.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Found {
    /// The best ones, and the best of those first.
    pub blocks: Vec<NodeId>,
    /// How many there are in all.
    pub total: usize,
}

/// All names on a map, ready to be searched.
pub(crate) struct Names(Vec<Spelled>);

/// A name as [`spell`] writes it, but without the spaces.
struct Spelled {
    letters: String,
    /// Where each word begins.
    words: Vec<usize>,
    /// The part that people use as a name: `App` for `App.tsx`, and `math` for `@shop/math`.
    short: Range<usize>,
}

/// How a part of a query fits a name, from the best way to the worst.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Fit {
    /// It is the name.
    Whole,
    /// The name begins with it.
    Start,
    /// So does a later word: `url` in `getUrlParts`.
    Word,
    /// It is somewhere else in the name.
    Inside,
    /// It has the beginnings of some of the words: `gup` or `geparts` in `getUrlParts`.
    Beginnings,
}

/// What someone typed, or a part of it.
struct Part<'a> {
    text: &'a str,
    letters: String,
    /// Which of the letters are capitals.
    capitals: Vec<bool>,
}

struct Query<'a> {
    whole: Part<'a>,
    /// Some of these can also be in the names of the containers, as in `App.render`.
    parts: Vec<Part<'a>>,
}

impl Names {
    pub(crate) fn new(graph: &Graph) -> Names {
        let spelled = |id| {
            let name = graph.node(id).name.as_str();
            let long = Spelled::new(name);
            let short = match graph.kind(id) {
                "file" => {
                    name.rsplit_once('.').map(|(name, _)| 0..Spelled::new(name).letters.len())
                }
                _ => name.rsplit_once('/').map(|(_, name)| {
                    let end = long.letters.len();
                    end - Spelled::new(name).letters.len()..end
                }),
            };
            Spelled { short: short.unwrap_or(long.short), ..long }
        };
        Names(graph.ids().map(spelled).collect())
    }

    pub(crate) fn find(
        &self,
        graph: &Graph,
        references: &[Reference],
        query: &str,
        limit: usize,
    ) -> Found {
        let query = Query::new(query);
        if query.whole.letters.is_empty() {
            return Found::default();
        }
        let mut uses = vec![0; self.0.len()];
        references.iter().for_each(|reference| uses[reference.to.index()] += 1);
        let rank = |id: NodeId| {
            let fits = self.fit(graph, &query, id)?;
            let Node { name, kind, .. } = graph.node(id);
            let is_other = !query.parts.iter().any(|part| part.is_literally_in(name));
            // There are so many of these that they would hide everything else.
            let is_data = matches!(kind, NodeKind::Field | NodeKind::Value);
            // The shorter the name, the more of it is what they typed. Among equals, whatever is
            // used the most is what people mean most often.
            let length = name.chars().count();
            Some((fits, is_other, is_data, length, Reverse(uses[id.index()]), id))
        };
        let is_code =
            |id: &NodeId| !matches!(graph.node(*id).kind, NodeKind::Workspace | NodeKind::Group);
        let mut found: Vec<_> = graph.ids().filter(is_code).filter_map(rank).collect();
        found.sort_unstable();
        let blocks = found.iter().take(limit).map(|&(.., id)| id).collect();
        Found { blocks, total: found.len() }
    }

    /// How well a block fits, and how well the ones around it do if they have to.
    fn fit(&self, graph: &Graph, query: &Query, id: NodeId) -> Option<(Fit, Fit)> {
        let name = &self.0[id.index()];
        let whole = Fit::of(&query.whole, name).map(|fit| (fit, Fit::Whole));
        if query.parts.len() < 2 || whole.is_some_and(|(fit, _)| fit == Fit::Whole) {
            return whole;
        }
        let in_name: Vec<Option<Fit>> =
            query.parts.iter().map(|part| Fit::of(part, name)).collect();
        let Some(best) = in_name.iter().flatten().min() else { return whole };
        let mut worst = Fit::Whole;
        for (part, _) in query.parts.iter().zip(&in_name).filter(|(_, fit)| fit.is_none()) {
            match self.fit_around(graph, part, id) {
                Some(fit) => worst = worst.max(fit),
                None => return whole,
            }
        }
        whole.into_iter().chain([(*best, worst)]).min()
    }

    /// How well a part fits the best one of the blocks around another one. Only words count there,
    /// because any letters are somewhere in a long path.
    fn fit_around(&self, graph: &Graph, part: &Part, id: NodeId) -> Option<Fit> {
        let next = |id: &NodeId| graph.container(*id).filter(|&id| id != NodeId::WORKSPACE);
        let around = std::iter::successors(next(&id), next);
        let fits = around.filter_map(|id| Fit::of(part, &self.0[id.index()]));
        fits.min().filter(|&fit| fit <= Fit::Word)
    }
}

impl Spelled {
    fn new(name: &str) -> Spelled {
        let mut spelled = Spelled { letters: String::new(), words: vec![0], short: 0..0 };
        for (letter, _) in spell(name) {
            match letter {
                ' ' => spelled.words.push(spelled.letters.len()),
                _ => spelled.letters.push(letter),
            }
        }
        spelled.short = 0..spelled.letters.len();
        spelled
    }
}

impl<'a> Query<'a> {
    fn new(text: &'a str) -> Query<'a> {
        let is_part = |letter: char| letter.is_alphanumeric() || "_-$@".contains(letter);
        let parts = text.split(|letter| !is_part(letter)).map(Part::new);
        let parts = parts.filter(|part| !part.letters.is_empty()).collect();
        Query { whole: Part::new(text), parts }
    }
}

impl<'a> Part<'a> {
    fn new(text: &'a str) -> Part<'a> {
        let mut part = Part { text, letters: String::new(), capitals: Vec::new() };
        for letter in text.chars().filter(|letter| letter.is_alphanumeric()) {
            for small in letter.to_lowercase() {
                part.letters.push(small);
                part.capitals.push(letter.is_uppercase());
            }
        }
        part
    }

    /// Whether a name has it the way it was typed. Without any capitals, nobody meant to say
    /// anything about them.
    fn is_literally_in(&self, name: &str) -> bool {
        match self.capitals.contains(&true) {
            true => name.contains(self.text),
            false => name.to_lowercase().contains(self.text),
        }
    }

    /// Whether it is made of the beginnings of some of the words in a name, in the same order.
    /// Capitals must begin a word: `gUP` fits `getUrlParts`, but not `groups`.
    fn has_beginnings_in(&self, name: &Spelled) -> bool {
        let letters: Vec<char> = self.letters.chars().collect();
        // Whether the words so far can account for so many of the letters.
        let mut reached = vec![false; letters.len() + 1];
        reached[0] = true;
        let ends = name.words.iter().skip(1).copied().chain([name.letters.len()]);
        for (&start, end) in name.words.iter().zip(ends) {
            let word = &name.letters[start..end];
            // From the end, so that no word counts twice.
            for from in (0..letters.len()).rev() {
                if !reached[from] {
                    continue;
                }
                let is_same = |&(at, letter): &(usize, char)| {
                    letters.get(at) == Some(&letter) && (at == from || !self.capitals[at])
                };
                let same = (from..).zip(word.chars()).take_while(is_same).count();
                reached[from + 1..=from + same].fill(true);
            }
        }
        reached[letters.len()]
    }
}

impl Fit {
    /// The part must not be empty.
    fn of(part: &Part, name: &Spelled) -> Option<Fit> {
        let Spelled { letters, words, short } = name;
        let part_letters = part.letters.as_str();
        if letters == part_letters || letters[short.clone()] == *part_letters {
            Some(Fit::Whole)
        } else if letters.starts_with(part_letters) {
            Some(Fit::Start)
        } else if words.iter().any(|&start| letters[start..].starts_with(part_letters)) {
            Some(Fit::Word)
        } else if letters.contains(part_letters) {
            Some(Fit::Inside)
        } else {
            part.has_beginnings_in(name).then_some(Fit::Beginnings)
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn fit(part: &str, name: &str) -> Option<Fit> {
        Fit::of(&Part::new(part), &Spelled::new(name))
    }

    #[test]
    fn letters_fit_a_name_in_several_ways() {
        let cases = [
            ("geturlparts", Fit::Whole),
            ("getu", Fit::Start),
            ("urlp", Fit::Word),
            ("rlpar", Fit::Inside),
            ("gup", Fit::Beginnings),
            ("geparts", Fit::Beginnings),
            ("gUP", Fit::Beginnings),
            ("getP", Fit::Beginnings),
        ];
        for name in ["getURLParts", "get_url_parts", "GetUrlParts"] {
            for (part, expected) in cases {
                assert_eq!(fit(part, name), Some(expected), "{part} in {name}");
            }
            for part in ["pug", "gpu", "gg", "getx", "geturlpartsx", "GEP"] {
                assert_eq!(fit(part, name), None, "{part} in {name}");
            }
        }
        assert_eq!(fit("a", ""), None);
        assert_eq!(fit("straße", "Straße"), Some(Fit::Whole));
    }

    proptest! {
        #[test]
        fn every_part_of_a_name_finds_it(name in "[a-zA-Z_ß0-9]{1,12}", cut in any::<(u8, u8)>()) {
            let all: Vec<char> = name.chars().filter(|letter| letter.is_alphanumeric()).collect();
            prop_assume!(!all.is_empty());
            let start = cut.0 as usize % all.len();
            let end = start + 1 + cut.1 as usize % (all.len() - start);
            let part: String = all[start..end].iter().collect();
            let fit = fit(&part, &name);
            prop_assert!(fit.is_some_and(|fit| fit <= Fit::Inside), "{} in {}: {:?}", part, name, fit);
            prop_assert_eq!(fit == Some(Fit::Whole), end - start == all.len());
        }
    }
}
