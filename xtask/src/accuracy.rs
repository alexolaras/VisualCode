//! Compares resolved references with what another tool says about the same commit.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Instant;

use anyhow::{Context as _, Result, ensure};
use plat_engine::{Folder, Graph, LanguageServer, Links, Places, Progress};
use plat_langs::VueMapper;
use plat_lsp::{Answer, Joined, Location, Place, RelPath, join};
use plat_model::{LangId, RefKind, Span, TileWire};
use plat_syntax::{Grammar, SourceFile};

use crate::answer_key::AnswerKey;
use crate::corpus::{self, Repo};
use crate::tools;

/// Share of calls, and of reads, that must lead to the same declaration as in the answer key.
fn bar(lang: LangId) -> f64 {
    match lang {
        // Both sides are rust-analyzer. A single difference means we lose answers.
        LangId::Rust => 1.0,
        // Two separate implementations of TypeScript.
        LangId::TypeScript | LangId::Python => 0.999,
        // Two programs built on the same compiler.
        LangId::CSharp => 0.999,
    }
}

pub fn run(names: &[&str]) -> Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let mut below = Vec::new();
    for repo in corpus::select(names)? {
        if !runtime.block_on(check(repo))? {
            below.push(repo.name);
        }
    }
    ensure!(below.is_empty(), "below the bar: {}", below.join(", "));
    Ok(())
}

#[derive(Default)]
struct Tally {
    references: usize,
    /// The answer key knows a target inside the repository.
    in_key: usize,
    agree: usize,
    missing: usize,
    different: usize,
    failed: usize,
}

async fn check(repo: &Repo) -> Result<bool> {
    let started = Instant::now();
    let folder =
        Folder::read(&repo.path(), &[repo.lang]).context("run `cargo xtask corpus` first")?;
    let files = &folder.sources;
    let lines: u32 = files.values().map(|source| source.lines.line_count()).sum();
    println!(
        "{}: {} files, {lines} lines, read and parsed in {:.2?}",
        repo.name,
        files.len(),
        started.elapsed()
    );
    let key = AnswerKey::of(repo, files)?;

    let started = Instant::now();
    // As in the window.
    let has_components = files.values().any(|source| source.grammar == Grammar::Vue);
    let packages = tools::servers()?.join("node_modules");
    let mapper = has_components.then(|| VueMapper::new(packages));
    let server = LanguageServer {
        lang: repo.lang,
        spec: plat_langs::server(repo.lang, repo.server()?),
        mapper,
    };
    let ready = Mutex::new(None);
    let progress = |progress| {
        if progress == Progress::Ready(repo.lang) {
            *ready.lock().expect("nothing panics here") = Some(Instant::now());
        }
    };
    let answers = plat_engine::resolve(&folder, &[server], progress).await;
    for (_, error) in &answers.failures {
        println!("  the server failed: {error}");
    }
    let ready = ready.into_inner()?.unwrap_or(started);
    println!("  server ready in {:.1?}", ready - started);
    println!("  all references resolved in {:.1?}", ready.elapsed());
    let mut warned = false;
    for (lang, problems) in &answers.problems {
        for warning in plat_langs::explain(*lang, problems) {
            println!("  the server warns: {warning}");
            warned = true;
        }
    }

    let started = Instant::now();
    let graph = Graph::new(&folder);
    let links = Links::new(&folder, &graph, &answers);
    let references = plat_engine::references(&folder, &graph, &links);
    let wires = plat_engine::wires(&graph, &references);
    let tiles = plat_engine::scene(&graph, &wires, &Places::default());
    // The others only go on with these in the containers around their ends.
    let is_between = |wire: &&TileWire| wire.from.is_some() && wire.to.is_some();
    println!(
        "  {} references between {} blocks, drawn as {} wires in {} scopes, placed in {:.2?}",
        references.len(),
        graph.ids().count(),
        tiles.iter().map(|tile| tile.wires.iter().filter(is_between).count()).sum::<usize>(),
        tiles.len(),
        started.elapsed(),
    );

    let mut tallies: BTreeMap<RefKind, Tally> = BTreeMap::new();
    let mut found = 0;
    let mut examples = Vec::new();
    for (file, given) in answers.by_file() {
        let source = &files[file];
        for (index, (site, answer)) in source.facts.sites.iter().zip(given).enumerate() {
            let tally = tallies.entry(site.kind).or_default();
            tally.references += 1;
            found += usize::from(matches!(answer, None | Some(Answer::Found(_))));
            tally.failed += usize::from(matches!(answer, Some(Answer::Failed(_))));
            let Some(expected) = key.targets(file, site.span.start) else { continue };
            let at = |(file, span): &(RelPath, Span)| {
                let SourceFile { lines, text, .. } = &files[file];
                let [start, end] = [span.start, span.end].map(|offset| lines.utf16(text, offset));
                join(&Location { place: Place::Inside(file.clone()), start, end }, files)
            };
            // The key says what a server would say, so its aliases lead on in the same way.
            let follow = |target| match target {
                Joined::Alias(home, alias) if home == *file => {
                    let alias = source.facts.sites[alias as usize].span.start;
                    let targets = key.targets(file, alias).unwrap_or_default().iter().map(at);
                    targets.filter(|it| !matches!(it, Joined::Alias(..))).collect()
                }
                target => vec![target],
            };
            let expected: Vec<Joined> = expected.iter().map(at).flat_map(follow).collect();
            if expected.is_empty() {
                continue;
            }
            let home = match site.owner {
                Some(owner) => Joined::Decl(file.clone(), owner),
                None => Joined::File(file.clone()),
            };
            if key.has_locals && expected.iter().all(|target| *target == home) {
                continue;
            }
            // The name of a parameter or variable. Those are no blocks, so there is no wire to lose.
            let is_local = |target| is_around(target, file, site.owner, source);
            if answer.is_none() && expected.iter().all(is_local) {
                continue;
            }
            tally.in_key += 1;
            let actual = answers.targets(file, index, files);
            let agrees =
                |target| expected.iter().any(|known| same(target, known, site.kind, files));
            if actual.iter().any(agrees) {
                tally.agree += 1;
                continue;
            }
            if actual.is_empty() {
                tally.missing += 1
            } else {
                tally.different += 1
            }
            let line = source.lines.utf8(site.span.start).line + 1;
            let show = |targets: &[Joined]| {
                targets.first().map_or("nothing".into(), |target| describe(target, files))
            };
            examples.push((
                site.kind,
                format!(
                    "{file}:{line} {}: {} instead of {}",
                    site.span.of(&source.text),
                    show(&actual),
                    show(&expected)
                ),
            ));
        }
    }

    println!(
        "  {:<12}{:>10}{:>10}{:>10}{:>9}{:>11}{:>8}",
        "", "found", "in key", "agree", "missing", "different", "failed"
    );
    let (mut calls, mut reads) = ((0, 0), (0, 0));
    let mut failed = 0;
    let total: usize = tallies.values().map(|tally| tally.references).sum();
    for (kind, tally) in &tallies {
        let share = 100.0 * tally.agree as f64 / tally.in_key.max(1) as f64;
        println!(
            "  {:<12}{:>10}{:>10}{share:>9.2}%{:>9}{:>11}{:>8}",
            format!("{kind:?}"),
            tally.references,
            tally.in_key,
            tally.missing,
            tally.different,
            tally.failed,
        );
        for (_, example) in examples.iter().filter(|(of, _)| of == kind).take(3) {
            println!("      {example}");
        }
        failed += tally.failed;
        let sum = match kind {
            RefKind::Call | RefKind::Instantiate | RefKind::Render => &mut calls,
            RefKind::Read => &mut reads,
            _ => continue,
        };
        *sum = (sum.0 + tally.agree, sum.1 + tally.in_key);
    }
    // We do not look for reads in all languages yet.
    let share =
        |(agree, all): (usize, usize)| if all == 0 { 1.0 } else { agree as f64 / all as f64 };
    let is_enough = |sum| share(sum) >= bar(repo.lang);
    let of_reads = match reads.1 {
        0 => String::new(),
        all => format!(" and {:.3}% of {all} reads", 100.0 * share(reads)),
    };
    // A server that knows it is missing something proves nothing.
    let passed = is_enough(calls) && is_enough(reads) && failed == 0 && calls.1 > 0 && !warned;
    println!(
        "  {}: {:.3}% of {} calls{of_reads} agree, {failed} lookups failed, {:.1}% of all \
         references resolved\n",
        if passed { "pass" } else { "FAIL" },
        100.0 * share(calls),
        calls.1,
        100.0 * found as f64 / total.max(1) as f64,
    );
    Ok(passed)
}

/// Whether a target is the declaration that a reference is in, or one around that.
fn is_around(target: &Joined, file: &RelPath, owner: Option<u32>, source: &SourceFile) -> bool {
    let Joined::Decl(target_file, target) = target else { return false };
    target_file == file && source.facts.is_around(Some(*target), owner)
}

/// Whether two targets are the same thing, given what is known about the answer key.
fn same(ours: &Joined, key: &Joined, kind: RefKind, files: &HashMap<RelPath, SourceFile>) -> bool {
    if ours == key {
        return true;
    }
    let (Joined::Decl(file, ours), Joined::Decl(key_file, key)) = (ours, key) else { return false };
    if file != key_file {
        return false;
    }
    let source = &files[file];
    let (decl, known) = (&source.facts.decls[*ours as usize], &source.facts.decls[*key as usize]);
    match source.grammar.lang() {
        // For `new Order()`, scip-dotnet names the type and the server its constructor. And for calls
        // to generic and extension methods, scip-dotnet always names the first of the overloads.
        LangId::CSharp => {
            decl.name == known.name && (decl.parent == Some(*key) || decl.parent == known.parent)
        }
        // In `new Logger(Order.name)`, scip-typescript takes `Order` for a call of its constructor.
        LangId::TypeScript => {
            kind == RefKind::Read && known.name == "constructor" && known.parent == Some(*ours)
        }
        LangId::Rust | LangId::Python => false,
    }
}

fn describe(target: &Joined, files: &HashMap<RelPath, SourceFile>) -> String {
    match target {
        Joined::Decl(file, index) => {
            let source = &files[file];
            let line = source.lines.utf8(source.facts.decls[*index as usize].name_span.start).line;
            let path = source.facts.local_path(*index);
            let path: String = path.iter().map(ToString::to_string).collect();
            format!("{file}:{} {path}", line + 1)
        }
        Joined::File(file) | Joined::Alias(file, _) => file.to_string(),
        Joined::Outside(uri) => uri.to_string(),
    }
}
