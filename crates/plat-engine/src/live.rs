//! Keeps the map of a folder up to date while people and programs change the code.
//!
//! After every change, there are four steps, and the map is shown after each one:
//!
//! 1. Only files that have changed are read again. That is enough to have all blocks right.
//! 2. The servers look up the references in those files.
//! 3. Then they do so for files that use what has changed.
//! 4. Once the code has not changed for a while, they look up everything again. A change can reach
//!    any other file through any number of steps, so this is the only way to be certain.
//!
//! The servers keep running in between. So the first three take a moment, and only the last one
//! takes as long as a new search.

use std::collections::BTreeSet;
use std::future::Future;
use std::io;
use std::panic::resume_unwind;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use plat_lsp::RelPath;
use plat_store::Store;
use tokio::sync::mpsc;
use tokio::task::spawn_blocking;
use tokio::time::{Instant, sleep_until};

use crate::doubts::Doubts;
use crate::watch::Watch;
use crate::{Answers, Folder, LanguageServer, Map, Progress, Sessions};

/// How long the code has to stay the same at least before everything is looked up again.
const QUIET: Duration = Duration::from_secs(5);

/// It also has to stay the same for this many times as long as that took the last time. In a large
/// repository, it keeps several processor cores busy, and that must not happen all the time.
const REST: u32 = 2;

/// Servers take a lot of memory. If nobody needs them for this long, they end.
const IDLE: Duration = Duration::from_secs(10 * 60);

/// What people can ask for while they look at a map.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wish {
    /// Language servers may look at the folder from now on.
    Trust,
    /// To read the folder again, and look up everything.
    Refresh,
    /// To arrange the parts of the map anew that have become hard to read.
    TidyUp,
    /// To put everything back to where it was before that.
    UndoTidyUp,
}

/// What there is to know about a map besides what is on it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct State {
    /// Whether everything has been looked up since the last change.
    pub is_settled: bool,
    /// Files that are looked up first, because they have changed or use something that has.
    pub doubts: usize,
    /// References that have been looked up, and how many there are, while all of them are.
    pub search: Option<(usize, usize)>,
    /// How many parts of the map have become hard to read. Only counted once it is settled.
    pub untidy: usize,
    /// Whether the last thing that happened was that those were arranged anew.
    pub is_tidied: bool,
    /// What does not work, in whole sentences.
    pub troubles: Vec<String>,
}

/// Makes the language servers for what is in a folder.
pub type Servers = Arc<dyn Fn(&Folder) -> Vec<LanguageServer> + Send + Sync>;

/// A map that follows its folder.
pub struct Live {
    pub map: Map,
    pub servers: Servers,
    /// Where to save it. `None` if that must not be replaced.
    pub store: Option<Store>,
    /// Whether language servers may look at the folder. They may run code from there.
    pub is_trusted: bool,
}

impl Live {
    /// Does all the work, until nobody can have a wish any more.
    ///
    /// `show` gets the map at the start and each time it is a new one, or `None` if only its state
    /// has changed.
    pub async fn run(
        self,
        mut wishes: mpsc::UnboundedReceiver<Wish>,
        show: impl Fn(Option<&Arc<Map>>, &State) + Send + Sync,
    ) {
        let root = self.map.folder().workspace.root().to_owned();
        let sessions = Sessions::default();
        let mut keeper = Keeper::new(self, show);
        keeper.show_map(keeper.map.clone()).await;
        // On some systems, this goes through the whole folder.
        let watch = compute(move || Watch::new(&root)).await;
        keeper.is_watched = watch.works();
        keeper.tell();
        let mut work: Option<Work> = None;
        let mut last_work = Instant::now();
        loop {
            if work.is_none() {
                work = keeper.next_work(&sessions);
            }
            let has_work = work.is_some();
            // Until it is time to look up everything, or to end the servers.
            let due = keeper.due.filter(|_| keeper.is_trusted);
            let wake = due.unwrap_or(last_work + IDLE);
            tokio::select! {
                biased;
                wish = wishes.recv() => match wish {
                    Some(Wish::Refresh) => {
                        work = None;
                        sessions.stop().await;
                        keeper.refresh().await;
                    }
                    Some(wish) => keeper.grant(wish).await,
                    None => break,
                },
                () = watch.changed() => {
                    let has_changed = keeper.follow().await;
                    // Answers about the old code are of no use any more. But as long as there are
                    // no wires at all, they are much better than none.
                    work = work.filter(|work| !has_changed || work.is_first);
                }
                news = async { work.as_mut().expect("it is there").news().await }, if has_work => {
                    match news {
                        News::Progress(done, of) => keeper.tell_progress(done, of),
                        News::Found(found) => {
                            work = None;
                            last_work = Instant::now();
                            keeper.take(found).await;
                        }
                    }
                }
                () = sleep_until(wake), if !has_work => {
                    if due.is_none() {
                        sessions.stop().await;
                        last_work = Instant::now();
                    }
                }
            }
        }
        drop(work);
        keeper.save().await;
        sessions.stop().await;
    }
}

/// Questions that servers are working on. They stop when this is dropped.
struct Work<'a> {
    answers: Pin<Box<dyn Future<Output = Found> + Send + 'a>>,
    progress: mpsc::UnboundedReceiver<Progress>,
    /// Whether nobody knew any wires before.
    is_first: bool,
}

enum News {
    Progress(usize, usize),
    Found(Found),
}

struct Found {
    answers: Answers,
    /// What the questions were about. The code may have changed since.
    map: Arc<Map>,
    /// The files with the references. `None` for all of them.
    files: Option<BTreeSet<RelPath>>,
    effort: Duration,
}

impl Work<'_> {
    /// Nothing is lost if this is given up.
    async fn news(&mut self) -> News {
        loop {
            tokio::select! {
                biased;
                found = &mut self.answers => return News::Found(found),
                Some(mut progress) = self.progress.recv() => {
                    while let Ok(later) = self.progress.try_recv() {
                        progress = later;
                    }
                    if let Progress::Resolved { done, of } = progress {
                        return News::Progress(done, of);
                    }
                }
            }
        }
    }
}

/// Has the current map, and knows what there is left to do.
struct Keeper<S> {
    map: Arc<Map>,
    /// The map before it was tidied up, as long as that was the last thing that happened.
    untidy: Option<Arc<Map>>,
    servers: Servers,
    store: Option<Store>,
    is_trusted: bool,
    is_watched: bool,
    /// Files to look up at once.
    doubts: Doubts,
    /// When to look up everything. `None` if nothing has changed since the last time.
    due: Option<Instant>,
    /// Whether that includes languages in which nothing has changed.
    is_all: bool,
    /// How long that took the last time.
    effort: Duration,
    is_saved: bool,
    not_read: Option<String>,
    not_saved: Option<String>,
    state: State,
    /// The last one that was shown.
    shown: State,
    show: S,
}

impl<S: Fn(Option<&Arc<Map>>, &State)> Keeper<S> {
    fn new(live: Live, show: S) -> Self {
        let Live { map, servers, store, is_trusted } = live;
        Keeper {
            due: (!map.outdated().is_empty()).then(Instant::now),
            map: Arc::new(map),
            untidy: None,
            servers,
            store,
            is_trusted,
            is_watched: true,
            doubts: Doubts::default(),
            is_all: false,
            effort: Duration::ZERO,
            is_saved: true,
            not_read: None,
            not_saved: None,
            state: State::default(),
            shown: State::default(),
            show,
        }
    }

    /// Starts on whatever is most urgent now.
    fn next_work<'a>(&mut self, sessions: &'a Sessions) -> Option<Work<'a>> {
        if !self.is_trusted {
            return None;
        }
        let Doubts { changed, users } = &self.doubts;
        let is_first = self.due.is_some() && self.map.is_new();
        let files = [changed, users].into_iter().find(|files| !files.is_empty() && !is_first);
        let files = files.cloned();
        let is_due = self.due.is_some_and(|due| is_first || due <= Instant::now());
        if files.is_none() && !is_due {
            return None;
        }
        if files.is_none() {
            self.tell_progress(0, 0);
        }
        let map = self.map.clone();
        let langs = if self.is_all { map.langs() } else { map.outdated() };
        let (sender, progress) = mpsc::unbounded_channel();
        let started = Instant::now();
        let answers = Box::pin(async move {
            let tell = |progress| {
                // Nobody has to listen.
                let _ = sender.send(progress);
            };
            let answers = match &files {
                Some(files) => map.look_up(sessions, files).await,
                None => map.search(sessions, &langs, tell).await,
            };
            Found { answers, map, files, effort: started.elapsed() }
        });
        Some(Work { answers, progress, is_first })
    }

    /// Takes over what has changed in the folder. Tells whether that was anything of interest.
    async fn follow(&mut self) -> bool {
        let folder = self.map.folder().clone();
        let folder = compute(move || folder.read_again()).await;
        self.replace_folder(folder).await
    }

    /// Reads everything again, and looks up all references.
    async fn refresh(&mut self) {
        let folder = self.map.folder().clone();
        let folder = compute(move || folder.read_afresh()).await;
        self.replace_folder(folder).await;
        (self.doubts, self.due, self.is_all) = (Doubts::default(), Some(Instant::now()), true);
        self.tell();
    }

    async fn replace_folder(&mut self, folder: io::Result<Folder>) -> bool {
        let folder = match folder {
            Ok(folder) => folder,
            Err(error) => {
                self.not_read = Some(format!("The folder cannot be read any more: {error}."));
                self.tell();
                return false;
            }
        };
        if self.not_read.take().is_some() {
            self.tell();
        }
        let (map, servers) = (self.map.clone(), self.servers.clone());
        let updated = compute(move || {
            let servers = servers(&folder);
            map.updated(Arc::new(folder), servers)
        });
        let Some((map, doubts)) = updated.await else { return false };
        self.doubts.extend(doubts);
        if !map.outdated().is_empty() {
            // Nobody installs packages all the time, and there can be a lot to find afterwards.
            let is_rare = !map.has_same_setups(&self.map);
            let rest = if is_rare { Duration::ZERO } else { self.effort * REST };
            self.due = Some(Instant::now() + QUIET.max(rest));
        }
        self.show_map(Arc::new(map)).await;
        true
    }

    /// Adds what the servers have found.
    async fn take(&mut self, Found { answers, map: asked, files, effort }: Found) {
        if files.is_none() {
            self.effort = effort;
        }
        let map = self.map.clone();
        let map = if let Some(files) = files {
            debug_assert!(asked.has_same_code(&map), "any change ends this work");
            self.doubts.remove(&files);
            let is_last = self.doubts.is_empty();
            compute(move || {
                let map = map.amended(&answers);
                if is_last { map.settled_for_now() } else { map }
            })
            .await
        } else if asked.has_same_code(&map) {
            (self.doubts, self.due, self.is_all) = (Doubts::default(), None, false);
            compute(move || map.with_answers(&answers)).await
        } else {
            let servers = self.servers.clone();
            let (map, doubts) = compute(move || {
                let found = asked.with_answers(&answers);
                let updated = found.updated(map.folder().clone(), servers(map.folder()));
                updated.unwrap_or_else(|| (found, Doubts::default()))
            })
            .await;
            self.doubts.extend(doubts);
            map
        };
        self.show_map(Arc::new(map)).await;
    }

    async fn grant(&mut self, wish: Wish) {
        match wish {
            Wish::Trust => {
                self.is_trusted = true;
                self.tell();
            }
            Wish::TidyUp => {
                let untidy = self.map.clone();
                let tidy = untidy.clone();
                let tidy = compute(move || tidy.tidied(&tidy.untidy())).await;
                self.show_map_after(Arc::new(tidy), Some(untidy)).await;
            }
            Wish::UndoTidyUp => {
                if let Some(untidy) = self.untidy.take() {
                    self.show_map(untidy).await;
                }
            }
            Wish::Refresh => self.refresh().await,
        }
    }

    async fn show_map(&mut self, map: Arc<Map>) {
        self.show_map_after(map, None).await;
    }

    /// Shows another map from now on. `untidy` is what it was made from by tidying up.
    async fn show_map_after(&mut self, map: Arc<Map>, untidy: Option<Arc<Map>>) {
        self.is_saved = Arc::ptr_eq(&map, &self.map);
        (self.map, self.untidy) = (map, untidy);
        self.state.search = None;
        self.renew_state();
        (self.show)(Some(&self.map), &self.state);
        self.shown = self.state.clone();
        if !self.is_trusted || self.doubts.is_empty() {
            self.save().await;
        }
        if self.state.is_settled {
            let map = self.map.clone();
            self.state.untidy = compute(move || map.untidy().len()).await;
            self.tell();
        }
    }

    /// Nothing is more urgent after that, so nobody has to wait for it.
    async fn save(&mut self) {
        if !self.is_saved
            && let Some(store) = self.store.clone()
        {
            let map = self.map.clone();
            let saved = compute(move || store.save(&map.saved())).await;
            self.not_saved = saved.err().map(|error| {
                format!("The map could not be saved, so it may look different next time: {error}.")
            });
            self.is_saved = true;
            self.tell();
        }
    }

    fn tell_progress(&mut self, done: usize, of: usize) {
        self.state.search = Some((done, of));
        self.tell();
    }

    /// Shows the state if it is a new one.
    fn tell(&mut self) {
        self.renew_state();
        if self.state != self.shown {
            (self.show)(None, &self.state);
            self.shown = self.state.clone();
        }
    }

    fn renew_state(&mut self) {
        self.state.is_settled = self.due.is_none() && self.doubts.is_empty();
        self.state.doubts = self.doubts.changed.len() + self.doubts.users.len();
        self.state.is_tidied = self.untidy.is_some();
        let not_watched = (!self.is_watched).then(|| NOT_WATCHED.to_owned());
        let troubles = [&self.not_read, &self.not_saved, &not_watched].into_iter().flatten();
        self.state.troubles = troubles.cloned().collect();
    }
}

const NOT_WATCHED: &str =
    "This folder cannot be watched, so changes of the code only show after a refresh.";

/// Runs something that takes a while in the background.
async fn compute<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    match spawn_blocking(work).await {
        Ok(result) => result,
        Err(error) => resume_unwind(error.into_panic()),
    }
}
