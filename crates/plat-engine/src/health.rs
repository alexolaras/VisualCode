use std::collections::HashMap;

use camino::Utf8Path;
use plat_langs::{explain, explain_failure};
use plat_lsp::Answer;

use crate::packages::packages;
use crate::{Answers, Folder, Omission};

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
    /// `answers` is `None` as long as no server was asked.
    pub fn check(folder: &Folder, answers: Option<&Answers>) -> Health {
        let mut health = Health::default();
        if let Some(answers) = answers {
            let sources = folder.sources.values();
            health.references = sources.map(|source| source.facts.sites.len()).sum();
            for answer in answers.by_file().flat_map(|(_, answers)| answers) {
                health.resolved += usize::from(matches!(answer, None | Some(Answer::Found(_))));
                health.failed += usize::from(matches!(answer, Some(Answer::Failed(_))));
            }
            for (lang, error) in &answers.failures {
                health.warnings.push(explain_failure(*lang, &error.to_string()));
            }
            for (lang, problems) in &answers.problems {
                health.warnings.extend(explain(*lang, problems));
            }
            if health.failed > 0 {
                let failed = health.failed;
                health.warnings.push(format!(
                    "{failed} references could not be looked up. Their wires are missing."
                ));
            }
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
