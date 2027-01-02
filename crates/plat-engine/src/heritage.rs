//! Which types are made from which, going by their names alone.
//!
//! That is not good enough for a wire, because different types can have the same name. But it tells
//! which members a language server has to be asked about. For each one, the server goes through all
//! of the code, and hardly any member of an interface or a class is ever implemented or overridden.

use std::collections::{HashMap, HashSet};

use plat_model::{NodeKind, RefKind, TypeFlavor};
use plat_syntax::{Decl, FileFacts, SourceFile};

pub(crate) struct Heritage<'a> {
    types: HashMap<&'a str, Type<'a>>,
}

/// All types with the same name.
#[derive(Default)]
struct Type<'a> {
    bases: HashSet<&'a str>,
    /// The names of members that can take the place of one in a base type.
    members: HashSet<&'a str>,
}

impl<'a> Heritage<'a> {
    pub(crate) fn new(sources: impl Iterator<Item = &'a SourceFile>) -> Heritage<'a> {
        let mut types: HashMap<&str, Type> = HashMap::new();
        for SourceFile { facts, text, .. } in sources {
            for decl in &facts.decls {
                if let Some(around) = type_around(facts, decl)
                    && !is_abstract(around)
                {
                    types.entry(&around.name).or_default().members.insert(&decl.name);
                }
            }
            // `implements Store`, after `import { BaseStore as Store }`
            let aliases = facts.aliases.iter();
            let aliases: HashMap<&str, &str> = aliases
                .map(|alias| (alias.name.of(text), facts.sites[alias.site as usize].span.of(text)))
                .collect();
            for site in &facts.sites {
                if matches!(site.kind, RefKind::Extends | RefKind::Implements)
                    && let Some(owner) = site.owner
                {
                    let name = site.span.of(text);
                    let base = aliases.get(name).copied().unwrap_or(name);
                    let owner = facts.decls[owner as usize].name.as_str();
                    types.entry(owner).or_default().bases.insert(base);
                }
            }
        }
        Heritage { types }
    }

    /// The names of all types that a type is made from, directly or not.
    pub(crate) fn bases(&self, name: &'a str) -> HashSet<&'a str> {
        let mut found = HashSet::new();
        let mut open = vec![name];
        while let Some(next) = open.pop() {
            let bases = self.types.get(next).map(|it| &it.bases).into_iter().flatten();
            open.extend(bases.filter(|&&base| base != name && found.insert(base)));
        }
        found
    }

    /// The members that may be implemented or overridden somewhere, as the names of the type and
    /// the member.
    pub(crate) fn overridable(&self) -> HashSet<(&'a str, &'a str)> {
        let mut found = HashSet::new();
        for &name in self.types.keys() {
            let bases = self.bases(name);
            for &base in &bases {
                // In `class Disk : Common, IStore`, a member of `Common` can be what `IStore` needs.
                let above = self.bases(base);
                let others = bases.iter().filter(|&other| *other != base && !above.contains(other));
                for class in others.chain([&name]) {
                    let members = self.types.get(class).map(|it| &it.members).into_iter().flatten();
                    found.extend(members.map(|&member| (base, member)));
                }
            }
        }
        found
    }
}

/// The type that a member belongs to.
pub(crate) fn type_around<'a>(facts: &'a FileFacts, decl: &Decl) -> Option<&'a Decl> {
    let around = &facts.decls[decl.parent? as usize];
    // A function in a decorator, as in `@Module({ create() {} }) class App {}`, is no member.
    let is_member = matches!(decl.kind, NodeKind::Callable(_) | NodeKind::Field)
        && decl.name_span.start > around.name_span.start;
    (is_member && matches!(around.kind, NodeKind::Type(_))).then_some(around)
}

/// Whether the members of a type only say what others have to look like.
pub(crate) fn is_abstract(decl: &Decl) -> bool {
    matches!(decl.kind, NodeKind::Type(TypeFlavor::Interface | TypeFlavor::Alias))
}

#[cfg(test)]
mod tests {
    use plat_syntax::Grammar;

    use super::*;

    fn overridable(grammar: Grammar, files: &[&str]) -> Vec<String> {
        let parse = |text: &&str| SourceFile::parse(grammar, (*text).to_owned());
        let sources: Vec<SourceFile> = files.iter().map(parse).collect();
        let heritage = Heritage::new(sources.iter());
        let found = heritage.overridable();
        // Without members that the base does not have.
        let mut names: Vec<String> = Vec::new();
        for source in &sources {
            for decl in &source.facts.decls {
                if let Some(around) = type_around(&source.facts, decl)
                    && found.contains(&(around.name.as_str(), decl.name.as_str()))
                {
                    names.push(format!("{}.{}", around.name, decl.name));
                }
            }
        }
        names.sort_unstable();
        names
    }

    #[test]
    fn only_members_that_a_class_repeats_are_worth_a_question() {
        let types = "
            export interface Store { load(): void; size: number; other(): void }
            export interface Big extends Store { flush(): void }
            export interface Unused { load(): void }
            export class Base { stop() {} run() {} }";
        let classes = "
            import { Base as Start, Big } from './types';
            class Disk extends Start implements Big { load() {} size = 1; flush() {} stop() {} }
            class Deep extends Disk { load() {} }
            class Loner { load() {} run() {} }";
        assert_eq!(
            overridable(Grammar::TypeScript, &[types, classes]),
            ["Base.stop", "Big.flush", "Disk.load", "Store.load", "Store.size"],
        );
    }

    #[test]
    fn a_base_class_can_have_what_an_interface_asks_for() {
        let code = "
            interface IStore { void Load(); void Save(); }
            class Common { void Load() {} void Other() {} }
            class Disk : Common, IStore { void Save() {} }
            partial class Part : IStore {}
            partial class Part { void Save() {} }
            class Loop : Loop { void Save() {} }";
        assert_eq!(overridable(Grammar::CSharp, &[code]), ["IStore.Load", "IStore.Save"]);
    }
}
