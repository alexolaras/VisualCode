use std::collections::HashMap;

use camino::Utf8Path;
use plat_langs::{explain, explain_failure};

use crate::packages::packages;
use crate::{Folder, Links, Omission};

/// How far the map can be trusted, and what would make it better.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Health {
    pub references: usize,
    /// References that are known to lead somewhere, on the map or outside.
    pub resolved: usize,
    /// References that a server did not manage to look up.
    pub failed: usize,
    /// Whole sentences, the most important ones first.
    pub warnings: Vec<String>,
}

impl Health {
    pub fn check(folder: &Folder, links: &Links) -> Health {
        let sites = folder.sources.values().flat_map(|source| &source.facts.sites);
        let references = sites.filter(|site| site.is_mention()).count();
        let (resolved, failed) = links.counts();
        let mut health = Health { references, resolved, failed, warnings: vec![] };
        for (lang, error, has_earlier) in links.failures() {
            health.warnings.push(explain_failure(lang, error, has_earlier));
        }
        for (lang, problems) in links.problems() {
            health.warnings.extend(explain(lang, problems));
        }
        if failed > 0 {
            health.warnings.push(format!(
                "{failed} references could not be looked up. Their wires are missing."
            ));
        }
        health.warnings.extend(not_installed(folder));
        health.warnings.extend(omitted(folder));
        health
    }
}

/// Without its dependencies, a package has fewer wires than it should, and nothing on the map
/// would show that.
fn not_installed(folder: &Folder) -> Option<String> {
    let root = folder.workspace.root();
    // Yarn can keep packages in archives. Those are not for us to look into.
    if root.join(".pnp.cjs").exists() {
        return None;
    }
    let mut gaps: Vec<(usize, usize, String)> = Vec::new();
    for package in packages(folder) {
        let home = root.join(&package.folder);
        let missing = package.dependencies.iter().filter(|name| !is_installed(&home, name)).count();
        if missing > 0 {
            gaps.push((missing, package.dependencies.len(), package.name.to_string()));
        }
    }
    // The biggest gap first. Ties keep the order of the packages.
    gaps.sort_by_key(|&(missing, ..)| std::cmp::Reverse(missing));
    let (missing, of, name) = gaps.first()?;
    let others = match gaps.len() - 1 {
        0 => String::new(),
        1 => " One other package has gaps too.".into(),
        others => format!(" {others} other packages have gaps too."),
    };
    Some(format!(
        "{name}: {missing} of {of} dependencies are not installed, so wires are missing.{others}"
    ))
}

/// Looks where Node.js would: in this folder and all folders around it.
fn is_installed(from: &Utf8Path, package: &str) -> bool {
    from.ancestors().any(|folder| folder.join("node_modules").join(package).exists())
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
