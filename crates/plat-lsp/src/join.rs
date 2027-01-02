use std::collections::HashMap;
use std::sync::Arc;

use plat_model::Name;
use plat_syntax::SourceFile;

use crate::{Location, Place, RelPath};

/// The source files of a workspace. Those that stay the same are shared with earlier versions of it.
pub type Sources = HashMap<RelPath, Arc<SourceFile>>;

/// Where a reference leads, in terms of what is on the map.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Joined {
    /// A declaration, by its index in the facts of the file.
    Decl(RelPath, u32),
    /// A file in the workspace, but no declaration in it. Imports of whole modules do this.
    File(RelPath),
    /// Another name for the target of this site, by its index in the facts of the file. Go on
    /// with the answer for that site.
    Alias(RelPath, u32),
    Outside(Name),
}

/// Finds the declaration a location belongs to.
///
/// The location is matched against the extent of declarations, never against
/// the position of their names. For `run = () => {}`, TypeScript points at the
/// function on the right, not at the name.
pub fn join(location: &Location, files: &Sources) -> Joined {
    let file = match &location.place {
        Place::Inside(file) => file,
        Place::Outside(uri) => return Joined::Outside(uri.clone()),
    };
    let Some(source) = files.get(file) else {
        return Joined::File(file.clone());
    };
    let offset = |at| source.lines.offset_of_utf16(&source.text, at);
    let (start, end) = (offset(location.start), offset(location.end));
    // Servers mean the file itself when they point at its very start, or at all of it. Its first
    // declaration may start there too, but nobody asked about that one.
    if start == 0 && (end == 0 || end as usize == source.text.len()) {
        return Joined::File(file.clone());
    }
    if let Some(alias) = source.facts.aliases.iter().find(|alias| alias.name.contains(start)) {
        return Joined::Alias(file.clone(), alias.site);
    }
    match source.facts.enclosing(start) {
        Some(index) => Joined::Decl(file.clone(), index),
        None => Joined::File(file.clone()),
    }
}

#[cfg(test)]
mod tests {
    use plat_model::LineCol;
    use plat_syntax::Grammar;

    use super::*;

    #[test]
    fn a_reference_to_a_file_is_not_one_to_its_first_declaration() {
        let file = RelPath::new("a.ts");
        let text = "export function first() {}\nexport const second = 2;\n";
        let source = SourceFile::parse(Grammar::TypeScript, text.to_owned());
        let files = Sources::from([(file.clone(), Arc::new(source))]);
        let target = |start: (u32, u32), end: (u32, u32)| {
            let [start, end] = [start, end].map(|(line, col)| LineCol { line, col });
            join(&Location { place: Place::Inside(file.clone()), start, end }, &files)
        };
        // What TypeScript answers for `import './a'`, `import * as a from './a'` and `first()`.
        assert_eq!(target((0, 0), (0, 0)), Joined::File(file.clone()));
        assert_eq!(target((0, 0), (2, 0)), Joined::File(file.clone()));
        assert_eq!(target((0, 16), (0, 21)), Joined::Decl(file.clone(), 0));
        // A whole declaration, as some servers mark it.
        assert_eq!(target((0, 0), (0, 26)), Joined::Decl(file.clone(), 0));
        assert_eq!(target((1, 13), (1, 19)), Joined::Decl(file.clone(), 1));
    }

    #[test]
    fn an_alias_leads_on_to_what_it_stands_for() {
        let file = RelPath::new("a.cs");
        let text = "using System;\nusing Rule = Shop.IPriceRule;\nclass A { Rule r; }\n";
        let source = SourceFile::parse(Grammar::CSharp, text.to_owned());
        let [start, end] = [6, 10].map(|col| LineCol { line: 1, col });
        let location = Location { place: Place::Inside(file.clone()), start, end };
        assert_eq!(source.facts.sites[0].span.of(text), "IPriceRule");
        let files = Sources::from([(file.clone(), Arc::new(source))]);
        assert_eq!(join(&location, &files), Joined::Alias(file, 0));
    }
}
