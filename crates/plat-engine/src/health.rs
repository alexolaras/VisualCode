use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use plat_langs::{explain, explain_failure};
use plat_model::{LangId, RefKind};

use crate::imports::{Gap, Install, Why, expected_gaps};
use crate::{Folder, Links, Omission};

/// How far the map can be trusted, and what would make it better.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Health {
    pub references: usize,
    /// References that are known to lead somewhere, on the map or outside.
    pub resolved: usize,
    /// References that a server did not manage to look up.
    pub failed: usize,
    /// Why wires are missing, or could be: so many that the map does not tell what depends on
    /// what. In whole sentences, the most important ones first.
    pub missing: Vec<String>,
    /// What else the user should know.
    pub warnings: Vec<String>,
}

/// One out of this many imports can lead nowhere before we call the map incomplete. Most
/// repositories have some example that nobody has installed the packages of.
const TOLERATED: usize = 100;

impl Health {
    pub fn check(folder: &Folder, links: &Links) -> Health {
        let sites = || folder.sources.values().flat_map(|source| &source.facts.sites);
        let references = sites().filter(|site| site.is_mention()).count();
        let (resolved, failed) = links.counts();
        let mut missing = Vec::new();
        for (lang, error, has_earlier) in links.failures() {
            missing.push(explain_failure(lang, error, has_earlier));
        }
        for (lang, problems) in links.problems() {
            missing.extend(explain(lang, problems));
        }
        if failed > 0 {
            missing.push(format!(
                "{failed} references could not be looked up. Their wires are missing."
            ));
        }

        let mut found = links.gaps().filter(|(lang, _)| *lang == LangId::TypeScript);
        let (gaps, when) = match found.next() {
            Some((_, gaps)) if gaps.has_earlier => (gaps.imports.clone(), When::Since),
            Some((_, gaps)) => (gaps.imports.clone(), When::Always),
            None => (expected_gaps(folder), When::Soon),
        };
        let lost: usize = gaps.iter().map(|gap| gap.imports).sum();
        let imports = sites().filter(|site| site.kind == RefKind::Import).count();
        let mut reasons: Vec<String> = Vec::new();
        reasons.extend(not_installed(&gaps, when));
        if links.gaps().any(|(_, gaps)| gaps.has_earlier) {
            reasons.push("Files that have not changed still have their old wires.".into());
        }
        reasons.extend(built(&gaps));
        reasons.extend(unknown(&gaps));
        let mut warnings = Vec::new();
        let is_serious = !missing.is_empty() || lost * TOLERATED > imports;
        if is_serious { &mut missing } else { &mut warnings }.extend(reasons);
        warnings.extend(omitted(folder));
        Health { references, resolved, failed, missing, warnings }
    }
}

/// Since when packages are missing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    /// Nobody has looked for wires yet.
    Soon,
    Always,
    /// There are wires from a time when they were there.
    Since,
}

/// Without its packages, code has fewer wires than it should, and nothing on the map would show
/// that.
fn not_installed(gaps: &[Gap], when: When) -> Option<String> {
    let mut places: BTreeMap<&Install, Vec<&Gap>> = BTreeMap::new();
    let mut ours: Vec<&str> = Vec::new();
    for gap in gaps {
        if let Why::NotInstalled { install, is_ours } = &gap.why {
            places.entry(install).or_default().push(gap);
            if *is_ours && !ours.contains(&gap.module.as_str()) {
                ours.push(&gap.module);
            }
        }
    }
    let mut places: Vec<_> = places.into_iter().collect();
    let lost = |gaps: &[&Gap]| gaps.iter().map(|gap| gap.imports).sum::<usize>();
    places.sort_by_key(|(_, gaps)| Reverse(lost(gaps)));
    let ((install, gaps), others) = places.split_first()?;

    let Install { folder, command, is_archived } = install;
    let place = if folder.is_empty() { String::new() } else { format!(" in `{folder}`") };
    let names: Vec<&str> = gaps.iter().map(|gap| gap.module.as_str()).collect();
    let what = if *is_archived {
        "Yarn keeps the packages in archives, which the language server cannot read".into()
    } else {
        let verb = if names.len() == 1 { "is" } else { "are" };
        format!("{} {verb} not installed", some_of(&names, "packages"))
    };
    let verb = if when == When::Since { "may be" } else { "are" };
    let effect = match lost(gaps) {
        _ if when == When::Soon => "wires will be missing".to_owned(),
        1 => format!("wires {verb} missing: 1 import leads nowhere"),
        lost => format!("wires {verb} missing: {lost} imports lead nowhere"),
    };
    let remedy = if *is_archived {
        format!("It can after `{command}`{place} with `nodeLinker: node-modules` in `.yarnrc.yml`.")
    } else {
        format!("Run `{command}`{place}, then refresh the map.")
    };
    let mut text = format!("{what}, so {effect}. {remedy}");
    if !others.is_empty() {
        let others: Vec<String> =
            others.iter().map(|(install, _)| format!("`{}`", install.folder)).collect();
        let others: Vec<&str> = others.iter().map(String::as_str).collect();
        text += &format!(" The same goes for {}.", some_of(&others, "other folders"));
    }
    if !ours.is_empty() && when == When::Always {
        let ours = some_of(&ours, "packages in this folder");
        text += &format!(" Until then, nothing shows which other packages use {ours}.");
    }
    Some(text)
}

/// Packages in the folder that others import, but not from their code.
fn built(gaps: &[Gap]) -> Option<String> {
    let gaps = gaps.iter().filter(|gap| gap.why == Why::Built);
    let mut names: Vec<&str> = gaps.map(|gap| gap.module.as_str()).collect();
    names.dedup();
    let which = match names.len() {
        0 => return None,
        1 => "Its `package.json` leads",
        _ => "Their `package.json` files lead",
    };
    let names = some_of(&names, "packages in this folder");
    Some(format!(
        "Nothing shows which other packages use {names}. {which} to built files, not to the code."
    ))
}

/// Imports of names that only a bundler knows, or that somebody forgot to write down.
fn unknown(gaps: &[Gap]) -> Option<String> {
    let files = gaps.iter().filter_map(|gap| match &gap.why {
        Why::Unknown { file } => Some((gap, file)),
        _ => None,
    });
    let files: Vec<_> = files.collect();
    let (first, file) = files.first()?;
    let example = format!("`{}` in {file}", first.module);
    let what = match files.iter().map(|(gap, _)| gap.imports).sum() {
        1 => format!("The import of {example} leads nowhere"),
        imports => format!("{imports} imports such as {example} lead nowhere"),
    };
    Some(format!(
        "{what}, so wires may be missing. No `package.json` or `tsconfig.json` says what that is."
    ))
}

/// The names if there are only a few, or else how many, with an example.
fn some_of(names: &[&str], what: &str) -> String {
    match names {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first, second] => format!("{first} and {second}"),
        [first, ..] => format!("{} {what} such as {first}", names.len()),
    }
}

fn omitted(folder: &Folder) -> Vec<String> {
    let mut reasons: HashMap<Omission, usize> = HashMap::new();
    for &why in folder.omitted.values() {
        *reasons.entry(why).or_default() += 1;
    }
    let mut reasons: Vec<_> = reasons.into_iter().collect();
    reasons.sort_unstable();
    let sentence = |(why, count)| match count {
        1 => format!("One file is not on the map: {why}."),
        _ => format!("{count} files are not on the map: {why}."),
    };
    reasons.into_iter().map(sentence).collect()
}
