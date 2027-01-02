//! Changes files of a repository while a map of it is open, the way people and programs do, and
//! compares the map with a new one each time it has settled.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, ensure};
use plat_engine::{Folder, Live, Map, Sessions, State, Wish};
use plat_model::{NodeId, NodeKind};
use plat_store::Saved;
use plat_syntax::{Grammar, SourceFile};
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep, timeout};

use crate::corpus::{self, Repo};
use crate::tools;

/// How often to let the map settle, and how many changes there are each time.
const ROUNDS: usize = 4;
const CHANGES: usize = 5;
/// In the last round, this many follow each other so quickly that the map cannot keep up.
const BURST: usize = 25;

/// Nothing takes longer than this.
const PATIENCE: Duration = Duration::from_secs(300);

pub fn run(names: &[&str]) -> Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let (seed, names) = match names {
        [seed, names @ ..] if seed.parse::<u64>().is_ok() => (seed.parse()?, names),
        names => (1, names),
    };
    for repo in corpus::select(names)? {
        runtime.block_on(check(repo, seed))?;
    }
    Ok(())
}

/// What was shown last, and when.
#[derive(Clone)]
struct Shown {
    map: Arc<Map>,
    state: State,
    at: Instant,
}

async fn check(repo: &'static Repo, seed: u64) -> Result<()> {
    println!("{}, with seed {seed}", repo.name);
    let root = tools::corpus().join("live").join(repo.name);
    if root.exists() {
        fs::remove_dir_all(&root)?;
    }
    let original = repo.path().canonicalize().context("run `cargo xtask corpus` first")?;
    copy(&original, &root)?;

    let servers = Arc::new(|folder: &Folder| {
        Vec::from_iter(repo.language_server(folder).inspect_err(|error| println!("{error}")).ok())
    });
    let new_map = || -> Result<Map> {
        let folder = Folder::read(&root, &[repo.lang])?;
        let servers = servers(&folder);
        Ok(Map::new(folder, servers, &Saved::default()))
    };
    let first = Shown { map: Arc::new(new_map()?), state: State::default(), at: Instant::now() };
    let (shown, mut news) = watch::channel(first.clone());
    let (wishes, granted) = mpsc::unbounded_channel::<Wish>();
    let show = move |map: Option<&Arc<Map>>, state: &State| {
        shown.send_modify(|shown| {
            if let Some(map) = map {
                shown.map = map.clone();
            }
            (shown.state, shown.at) = (state.clone(), Instant::now());
        });
    };
    let live = Live { map: new_map()?, servers: servers.clone(), store: None, is_trusted: true };
    let live = tokio::spawn(live.run(granted, show));
    let started = Instant::now();
    let settled = until(&mut news, |shown| shown.state.is_settled).await?;
    println!("  all wires after {:.1?}", settled.at - started);

    let mut editor = Editor::new(root.clone(), &settled.map, seed);
    let mut times: Vec<[Duration; 3]> = Vec::new();
    for round in 1..=ROUNDS {
        if round < ROUNDS {
            for _ in 0..CHANGES {
                times.extend(follow(&mut editor, &mut news).await?);
            }
        } else {
            for _ in 0..BURST {
                editor.change()?;
                sleep(Duration::from_millis(editor.rng.u64(..250))).await;
            }
            println!("  {BURST} changes in a row");
            until(&mut news, |shown| shown.state.doubts == 0).await?;
        }
        let (quiet, quick) = (Instant::now(), news.borrow().map.clone());
        let kept = until(&mut news, |shown| shown.state.is_settled).await?;
        let took = kept.at.saturating_duration_since(quiet);
        let fresh = new_map()?;
        let sessions = Sessions::default();
        let answers = fresh.search(&sessions, &fresh.langs(), |_| {}).await;
        sessions.stop().await;
        let fresh = fresh.with_answers(&answers);
        // What nobody could know from looking at the files that have changed and at their users.
        let late =
            differences(&quick, &kept.map).into_iter().map(|(_, count)| count).sum::<usize>();
        let count = fresh.references().len();
        println!(
            "  round {round}: settled after {took:.1?}. {late} of {count} references were wrong until then"
        );
        compare(&kept.map, &fresh)?;
    }
    for (step, name) in ["blocks", "its wires", "its users"].into_iter().enumerate() {
        let mut times: Vec<Duration> = times.iter().map(|time| time[step]).collect();
        times.sort_unstable();
        if let (Some(middle), Some(last)) = (times.get(times.len() / 2), times.last()) {
            println!("  {name}: {middle:.0?} in the middle case, at most {last:.0?}");
        }
    }
    drop(wishes);
    live.await?;
    fs::remove_dir_all(&root)?;
    Ok(())
}

/// Changes a file, and measures how long it takes until the map has its blocks, its wires, and those
/// of files that use it. `None` if the change makes no difference to the map.
async fn follow(
    editor: &mut Editor,
    news: &mut watch::Receiver<Shown>,
) -> Result<Option<[Duration; 3]>> {
    let before = news.borrow().map.clone();
    let what = editor.change()?;
    let started = Instant::now();
    let is_new = |shown: &Shown| !Arc::ptr_eq(&shown.map, &before);
    let Ok(blocks) = timeout(Duration::from_secs(2), until(news, is_new)).await else {
        println!("  {what}: no difference");
        return Ok(None);
    };
    let blocks = blocks?;
    let is_done = |shown: &Shown| shown.state.doubts == 0;
    let is_next = |shown: &Shown| !Arc::ptr_eq(&shown.map, &blocks.map) && shown.at > blocks.at;
    let wires = until(news, |shown| is_done(shown) || is_next(shown)).await?;
    let users = until(news, is_done).await?;
    let time = [&blocks, &wires, &users].map(|it| it.at.saturating_duration_since(started));
    let [blocks, wires, users] = time;
    println!("  {what}: blocks {blocks:.0?}, its wires {wires:.0?}, its users {users:.0?}");
    Ok(Some(time))
}

async fn until(news: &mut watch::Receiver<Shown>, is_it: impl Fn(&Shown) -> bool) -> Result<Shown> {
    let found = timeout(PATIENCE, news.wait_for(|shown| is_it(shown))).await;
    Ok(found.context("nothing happens any more")??.clone())
}

/// One out of this many references may differ from a new map. What TypeScript makes of some chains of
/// calls depends on what it was asked before, so even two new maps are not always the same.
const SURE: usize = 10_000;

/// Fails if a map differs from a new one. Shows each reference that does.
fn compare(kept: &Map, fresh: &Map) -> Result<()> {
    let blocks = |map: &Map| -> BTreeMap<String, u32> {
        let graph = map.graph();
        let ids = graph.ids().filter(|&id| graph.node(id).kind != NodeKind::Group);
        ids.map(|id| (graph.node(id).key.to_string(), graph.node(id).lines)).collect()
    };
    ensure!(blocks(kept) == blocks(fresh), "the map has other blocks than a new one");
    let different = differences(kept, fresh);
    different.iter().for_each(|(what, count)| println!("    {count} times more or less: {what}"));
    let different: usize = different.into_iter().map(|(_, count)| count).sum();
    ensure!(different * SURE <= fresh.references().len(), "the map is not like a new one");
    let missing = [kept, fresh].map(|map| map.health().missing);
    ensure!(missing[0] == missing[1], "{missing:?}");
    Ok(())
}

/// The references that one of two maps has more of than the other, and how many more.
fn differences(a: &Map, b: &Map) -> Vec<(String, usize)> {
    let references = |map: &Map| {
        let key = |id: NodeId| map.graph().node(id).key.to_string();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for it in map.references() {
            let what = format!("{} -> {} {:?}", key(it.from), key(it.to), it.kind);
            *counts.entry(what).or_default() += 1;
        }
        counts
    };
    let [a, b] = [a, b].map(references);
    let all: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    let count = |what: &String| {
        let [a, b] = [&a, &b].map(|side| side.get(what).copied().unwrap_or(0));
        a.abs_diff(b)
    };
    let all = all.into_iter().map(|what| (what.clone(), count(what)));
    all.filter(|(_, count)| *count > 0).collect()
}

/// Changes files the way that people and programs do, but at random.
struct Editor {
    root: PathBuf,
    rng: fastrand::Rng,
    /// The files at the start, in an order that does not vary.
    files: Vec<(String, String)>,
}

impl Editor {
    fn new(root: PathBuf, map: &Map, seed: u64) -> Editor {
        let sources = map.folder().sources.iter();
        let mut files: Vec<_> =
            sources.map(|(file, source)| (file.as_str().to_owned(), source.text.clone())).collect();
        files.sort_unstable();
        Editor { root, rng: fastrand::Rng::with_seed(seed), files }
    }

    /// Changes one file, and tells how.
    fn change(&mut self) -> Result<String> {
        let (file, original) = self.files[self.rng.usize(..self.files.len())].clone();
        let path = self.root.join(&file);
        let text = fs::read_to_string(&path).ok();
        let grammar = Grammar::for_path(&file).context("it was read before")?;
        let Some(text) = text else {
            fs::write(&path, original)?;
            return Ok(format!("{file} is back"));
        };
        let source = SourceFile::parse(grammar, text.clone());
        let decls = &source.facts.decls;
        let decl = (!decls.is_empty()).then(|| &decls[self.rng.usize(..decls.len())]);
        let cut = |span: plat_model::Span, by: &str| {
            format!("{}{by}{}", &text[..span.start as usize], &text[span.end as usize..])
        };
        let (new, what) = match (self.rng.u32(..10), decl) {
            (0, _) => {
                fs::remove_file(&path)?;
                return Ok(format!("{file} is gone"));
            }
            (1, _) => {
                let name = file.replacen('.', &format!("-{}.", self.rng.u32(..1000)), 1);
                write(&self.root.join(&name), &text)?;
                return Ok(format!("{name} is a copy"));
            }
            (2, _) => (original, "as it was at first".to_owned()),
            (3, _) => (format!("\n{text}"), "moved down by a line".to_owned()),
            (4 | 5, Some(decl)) => (cut(decl.extent, ""), format!("without {}", decl.name)),
            (6 | 7, Some(decl)) => {
                (cut(decl.name_span, "renamedByTest"), format!("another name for {}", decl.name))
            }
            // Cuts a statement or a block in two now and then, like someone who is still typing.
            _ => {
                let lines: Vec<&str> = text.split_inclusive('\n').collect();
                let line = self.rng.usize(..lines.len().max(1));
                let rest = lines.iter().skip(line + 1);
                let kept: String = lines.iter().take(line).chain(rest).copied().collect();
                (kept, format!("without line {}", line + 1))
            }
        };
        write(&path, &new)?;
        Ok(format!("{file} {what}"))
    }
}

/// Like many editors: nobody ever sees half of the file.
fn write(path: &Path, text: &str) -> Result<()> {
    let beside = path.with_added_extension("tmp");
    fs::write(&beside, text)?;
    Ok(fs::rename(beside, path)?)
}

/// Copies a folder without its history. Links that lead inside of it do so in the copy as well.
fn copy(from: &Path, to: &Path) -> Result<()> {
    let mut links = Vec::new();
    let mut open = vec![from.to_owned()];
    while let Some(folder) = open.pop() {
        let inside = |path: &Path| to.join(path.strip_prefix(from).unwrap_or(path));
        fs::create_dir_all(inside(&folder))?;
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let (path, kind) = (entry.path(), entry.file_type()?);
            if kind.is_symlink() {
                // Some lead nowhere.
                let target = fs::canonicalize(&path).ok();
                links.extend(target.map(|target| (inside(&target), inside(&path))));
            } else if !kind.is_dir() {
                fs::copy(&path, inside(&path))?;
            } else if entry.file_name() != ".git" {
                open.push(path);
            }
        }
    }
    // They can only be made once there is something at the other end.
    links.iter().try_for_each(|(target, link)| corpus::make_link(target, link))
}
