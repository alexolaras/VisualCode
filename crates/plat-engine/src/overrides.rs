//! What the members of TypeScript's classes implement and override.
//!
//! Its server only tells what implements a member of an interface or an abstract class. It takes
//! long for that, and says nothing about other classes. But it knows exactly which types a class is
//! made from. A type has no two members with the same name, so the rest is easy.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use plat_lsp::{Answer, Joined, Location, Place, RelPath, Sources};
use plat_model::{LangId, NodeKind, RefKind};
use plat_syntax::{Decl, SourceFile};

use crate::Answers;
use crate::heritage::{is_abstract, type_around};

/// A declaration, by its file and its index there.
pub(crate) type Id<'a> = (&'a RelPath, u32);

/// The name of a member, and whether it is `static`.
type Name<'a> = (&'a str, bool);

struct Types<'a> {
    sources: &'a Sources,
    /// The types that each one names after `extends` and `implements`.
    bases: BTreeMap<Id<'a>, Vec<Id<'a>>>,
    /// Several declarations with the same name are the overloads of one method.
    members: HashMap<Id<'a>, BTreeMap<Name<'a>, Vec<u32>>>,
}

/// Where each member leads that takes the place of others, by its file and the position of its site
/// there.
///
/// `known` tells which types a reference leads to if it is in a file without answers.
pub(crate) fn overrides<'a>(
    answers: &Answers,
    sources: &'a Sources,
    known: impl Fn(&RelPath, usize) -> Vec<Id<'a>>,
) -> BTreeMap<(RelPath, usize), Answer> {
    let types = Types::new(answers, sources, known);
    let mut found: BTreeMap<Id, Vec<Id>> = BTreeMap::new();
    for &class in types.bases.keys().filter(|&&id| !is_abstract(types.decl(id))) {
        let above = types.above(class);
        // The members of the class are those that it declares, and then those of its base classes.
        let classes = above.iter().filter(|&&id| !is_abstract(types.decl(id)));
        let classes: Vec<Id> = [class].into_iter().chain(classes.copied()).collect();
        for &base in &above {
            for (name, replaced) in types.members.get(&base).into_iter().flatten() {
                let has_it =
                    |&&id: &&Id| types.members.get(&id).is_some_and(|it| it.contains_key(name));
                // The one that counts for this class. It can be a base class that knows nothing of the
                // interface, or the very one whose members we go through.
                let Some(&nearest) = classes.iter().find(has_it) else { continue };
                if nearest == base {
                    continue;
                }
                for &member in &types.members[&nearest][name] {
                    let bases = found.entry((nearest.0, member)).or_default();
                    bases.extend(replaced.iter().map(|&base_member| (base.0, base_member)));
                }
            }
        }
    }
    let answer = |(member, mut bases): (Id, Vec<Id>)| {
        bases.sort_unstable();
        bases.dedup();
        let sites = &sources[member.0].facts.sites;
        let is_name = |site: &plat_syntax::Site| {
            site.kind == RefKind::Override && site.owner == Some(member.1)
        };
        let site = sites.iter().position(is_name)?;
        let bases = bases.into_iter().map(|base| types.location(base)).collect();
        Some(((member.0.clone(), site), Answer::Found(bases)))
    };
    found.into_iter().filter_map(answer).collect()
}

impl<'a> Types<'a> {
    fn new(
        answers: &Answers,
        sources: &'a Sources,
        known: impl Fn(&RelPath, usize) -> Vec<Id<'a>>,
    ) -> Self {
        let mut types = Types { sources, bases: BTreeMap::new(), members: HashMap::new() };
        for (file, source) in sources {
            if source.grammar.lang() != LangId::TypeScript {
                continue;
            }
            for (index, site) in source.facts.sites.iter().enumerate() {
                if let (RefKind::Extends | RefKind::Implements, Some(owner)) =
                    (site.kind, site.owner)
                {
                    let decl = |target| match target {
                        Joined::Decl(file, decl) => Some((sources.get_key_value(&file)?.0, decl)),
                        _ => None,
                    };
                    let mut targets: Vec<Id> = match answers.by_file.contains_key(file) {
                        true => {
                            let targets = answers.targets(file, index, sources).into_iter();
                            targets.filter_map(decl).collect()
                        }
                        false => known(file, index),
                    };
                    targets.retain(|&id| matches!(types.decl(id).kind, NodeKind::Type(_)));
                    types.bases.entry((file, owner)).or_default().extend(targets);
                }
            }
            for (index, decl) in (0..).zip(&source.facts.decls) {
                // `#lock` is private to a class, whatever others call their members.
                let is_member =
                    type_around(&source.facts, decl).is_some() && !decl.name.starts_with('#');
                if let Some(around) = decl.parent.filter(|_| is_member) {
                    let name = (decl.name.as_str(), is_static(decl, &source.text));
                    let members = types.members.entry((file, around)).or_default();
                    members.entry(name).or_default().push(index);
                }
            }
        }
        types
    }

    fn decl(&self, (file, decl): Id) -> &'a Decl {
        &self.sources[file].facts.decls[decl as usize]
    }

    /// All types that one is made from, directly or not. The nearest come first.
    fn above(&self, id: Id<'a>) -> Vec<Id<'a>> {
        let (mut found, mut seen) = (Vec::new(), HashSet::from([id]));
        let mut open = VecDeque::from([id]);
        while let Some(next) = open.pop_front() {
            for &base in self.bases.get(&next).into_iter().flatten() {
                if seen.insert(base) {
                    found.push(base);
                    open.push_back(base);
                }
            }
        }
        found
    }

    fn location(&self, id: Id) -> Location {
        let SourceFile { lines, text, .. } = &*self.sources[id.0];
        let name = self.decl(id).name_span;
        let [start, end] = [name.start, name.end].map(|at| lines.utf16(text, at));
        Location { place: Place::Inside(id.0.clone()), start, end }
    }
}

/// Whether a member belongs to the class itself, going by the words in front of its name.
fn is_static(decl: &Decl, text: &str) -> bool {
    let before = &text[decl.extent.start as usize..decl.name_span.start as usize];
    let modifiers = [
        "static",
        "public",
        "protected",
        "private",
        "declare",
        "abstract",
        "override",
        "readonly",
        "accessor",
        "async",
        "async*",
        "*",
        "get",
        "set",
    ];
    let is_modifier = |word: &&str| modifiers.contains(word);
    before.split_whitespace().rev().take_while(is_modifier).any(|word| word == "static")
}
