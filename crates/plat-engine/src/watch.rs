//! Notices when something in a folder changes.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use camino::Utf8Path;
use notify::event::{ModifyKind, RemoveKind};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use tokio::sync::Notify;
use tokio::time::{Instant, sleep, sleep_until};

use crate::folder::is_about_code;
use crate::setup::NOTES;

/// Editors write several files at once, and some of them in several steps. Changes that follow each
/// other this closely count as one.
const QUIET: Duration = Duration::from_millis(75);
/// But nobody waits longer than this for the first of them.
const MOST: Duration = Duration::from_millis(300);

/// While Git is at work, the folder is halfway between two versions. How often to look if it is done.
const LOCKED: Duration = Duration::from_millis(50);
/// A lock that is older than this was left behind by something that crashed.
const STALE: Duration = Duration::from_secs(30);

/// Watches a folder until it is dropped.
pub(crate) struct Watch {
    changes: Arc<Changes>,
    /// `None` if this does not work here.
    watcher: Option<RecommendedWatcher>,
    lock: Option<PathBuf>,
}

struct Changes {
    /// When the first and the last one happened that nobody knows of yet.
    times: Mutex<Option<(Instant, Instant)>>,
    happened: Notify,
}

impl Changes {
    fn times(&self) -> MutexGuard<'_, Option<(Instant, Instant)>> {
        self.times.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Watch {
    pub(crate) fn new(folder: &Utf8Path) -> Watch {
        // Something can have happened since the folder was read.
        let now = Instant::now();
        let times = Mutex::new(Some((now, now)));
        let changes = Arc::new(Changes { times, happened: Notify::new() });
        let (root, seen) = (folder.as_std_path().to_owned(), changes.clone());
        let notice = move |event: notify::Result<notify::Event>| {
            // After an error, some events can be missing.
            if event.is_ok_and(|event| !is_of_interest(&root, &event)) {
                return;
            }
            let now = Instant::now();
            let mut times = seen.times();
            *times = Some((times.map_or(now, |(first, _)| first), now));
            drop(times);
            seen.happened.notify_one();
        };
        let watcher = notify::recommended_watcher(notice).and_then(|mut watcher| {
            watcher.watch(folder.as_std_path(), RecursiveMode::Recursive)?;
            Ok(watcher)
        });
        if let Err(error) = &watcher {
            tracing::warn!(%error, %folder, "cannot watch the folder");
        }
        Watch { changes, watcher: watcher.ok(), lock: lock_of(folder.as_std_path()) }
    }

    pub(crate) fn works(&self) -> bool {
        self.watcher.is_some()
    }

    /// Waits until something has changed and things have calmed down. Nothing is lost if nobody
    /// waits for a while, or gives up waiting.
    pub(crate) async fn changed(&self) {
        loop {
            let times = *self.changes.times();
            let Some((first, last)) = times else {
                self.changes.happened.notified().await;
                continue;
            };
            let due = (last + QUIET).min(first + MOST);
            if Instant::now() < due {
                tokio::select! {
                    () = sleep_until(due) => {}
                    () = self.changes.happened.notified() => {}
                }
            } else if self.lock.as_deref().is_some_and(is_locked) {
                sleep(LOCKED).await;
            } else {
                *self.changes.times() = None;
                return;
            }
        }
    }
}

/// Whether an event can make a difference to the map.
fn is_of_interest(root: &Path, event: &notify::Event) -> bool {
    if event.need_rescan() {
        return true;
    }
    if matches!(event.kind, EventKind::Access(_)) {
        return false;
    }
    // A folder that comes, goes or gets another name does so with all that is in there, and nobody
    // mentions that. Changes in there are mentioned on their own.
    let is_whole =
        matches!(event.kind, EventKind::Modify(ModifyKind::Name(_))) || !event.kind.is_modify();
    let is_plain_file = |path: &Path| match fs::metadata(path) {
        Ok(metadata) => metadata.is_file(),
        Err(_) => event.kind == EventKind::Remove(RemoveKind::File),
    };
    event.paths.iter().any(|path| {
        let inside = path.strip_prefix(root).unwrap_or(path);
        let parts: Vec<&str> = inside
            .components()
            .filter_map(|part| match part {
                Component::Normal(name) => name.to_str(),
                _ => None,
            })
            .collect();
        let Some((&name, folders)) = parts.split_last() else { return true };
        if parts.contains(&".git") {
            return false;
        }
        if folders.contains(&"node_modules") {
            // What is installed, and not what is in there.
            let is_scope = |name: &&str| name.starts_with('@');
            let home = folders.iter().rposition(|name| !is_scope(name));
            return NOTES.contains(&name) || home.is_some_and(|at| folders[at] == "node_modules");
        }
        is_about_code(name) || name == "project.assets.json" || is_whole && !is_plain_file(path)
    })
}

/// The file that is there while Git changes the folder.
fn lock_of(folder: &Path) -> Option<PathBuf> {
    let git = folder.ancestors().map(|around| around.join(".git")).find(|git| git.exists())?;
    if git.is_dir() {
        return Some(git.join("index.lock"));
    }
    // In a worktree or a submodule, it says where the real one is.
    let text = fs::read_to_string(&git).ok()?;
    let real = text.strip_prefix("gitdir:")?.trim();
    Some(git.parent()?.join(real).join("index.lock"))
}

fn is_locked(lock: &Path) -> bool {
    let modified = fs::metadata(lock).and_then(|metadata| metadata.modified());
    modified.is_ok_and(|modified| {
        SystemTime::now().duration_since(modified).unwrap_or_default() < STALE
    })
}

#[cfg(test)]
mod tests {
    use notify::event::{CreateKind, DataChange, RenameMode};
    use tokio::time::timeout;

    use super::*;

    /// A new folder with these files, for one test.
    fn folder(test: &str, files: &[&str]) -> camino::Utf8PathBuf {
        let folder = std::env::temp_dir().join(format!("plat-watch-{}-{test}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        for file in files {
            let path = folder.join(file);
            fs::create_dir_all(path.parent().expect("it is in the folder")).expect("a folder");
            fs::write(path, "").expect("a file");
        }
        let folder = dunce::canonicalize(&folder).expect("it was just made");
        folder.try_into().expect("a path that we can write down")
    }

    #[test]
    fn only_what_can_change_the_map_is_of_interest() {
        let root = folder("interest", &["src/a.ts", "logs/today.log", "my.app/a.ts"]);
        let is_of_interest = |kind, path: &str| {
            let event = notify::Event::new(kind).add_path(root.join(path).into());
            is_of_interest(root.as_std_path(), &event)
        };
        let edit = EventKind::Modify(ModifyKind::Data(DataChange::Content));
        for path in ["src/a.ts", "App.vue", "web/tsconfig.json", "Shop.csproj", ".gitignore"] {
            assert!(is_of_interest(edit, path), "{path}");
        }
        for path in ["logs/today.log", "README.md", ".git/index", ".git/refs/heads/a.ts"] {
            assert!(!is_of_interest(edit, path), "{path}");
        }
        // What is installed, and not what it is made of.
        for path in ["node_modules/.package-lock.json", "web/node_modules/@shop/core"] {
            assert!(is_of_interest(EventKind::Create(CreateKind::Any), path), "{path}");
        }
        assert!(!is_of_interest(edit, "node_modules/react/index.d.ts"));
        assert!(is_of_interest(edit, "Core/obj/project.assets.json"));

        // Folders count for all that is in them, whatever they are called.
        let rename = EventKind::Modify(ModifyKind::Name(RenameMode::Any));
        for path in ["src", "my.app", "gone", "gone.app"] {
            assert!(is_of_interest(rename, path), "{path}");
        }
        assert!(!is_of_interest(rename, "logs/today.log"));
        assert!(!is_of_interest(EventKind::Remove(RemoveKind::File), "logs/gone.log"));
        assert!(!is_of_interest(EventKind::Access(notify::event::AccessKind::Any), "src/a.ts"));
        // Windows says this when something in the folder has changed.
        assert!(!is_of_interest(EventKind::Modify(ModifyKind::Any), "src"));
    }

    const SOON: Duration = Duration::from_secs(10);

    #[tokio::test]
    async fn changes_are_noticed_once_things_are_calm() {
        let root = folder("calm", &["src/a.ts", "b.ts"]);
        let watch = Watch::new(&root);
        assert!(watch.works());
        timeout(SOON, watch.changed()).await.expect("nobody knows what happened before");
        // Whatever is still to come from making the folder.
        while timeout(Duration::from_millis(500), watch.changed()).await.is_ok() {}

        let changed = async |what: &str| {
            timeout(SOON, watch.changed()).await.unwrap_or_else(|_| panic!("{what}"));
        };
        fs::write(root.join("src/a.ts"), "let a = 1;").expect("a file");
        changed("a new text").await;
        // The way many editors save.
        fs::write(root.join("src/a.ts.tmp"), "let a = 2;").expect("a file");
        fs::rename(root.join("src/a.ts.tmp"), root.join("src/a.ts")).expect("the same file");
        changed("a file that takes the place of another").await;
        fs::rename(root.join("src"), root.join("code")).expect("another name");
        changed("another name for a folder").await;
        fs::remove_file(root.join("b.ts")).expect("it is there");
        changed("a file that is gone").await;

        // Several changes at once are one.
        let started = Instant::now();
        for index in 0..20 {
            fs::write(root.join(format!("c{index}.ts")), "").expect("a file");
        }
        changed("many files").await;
        assert!(started.elapsed() >= QUIET);
        drop(watch);
        fs::remove_dir_all(&root).expect("nobody else needs it");
    }

    #[tokio::test]
    async fn nobody_looks_while_git_is_at_work() {
        let root = folder("git", &[".git/HEAD", "work/src/a.ts"]);
        let lock = root.join(".git/index.lock");
        fs::write(&lock, "").expect("a file");
        // The folder can be any part of the repository.
        let watch = Watch::new(&root.join("work"));
        assert!(timeout(QUIET * 4, watch.changed()).await.is_err());
        fs::remove_file(&lock).expect("it is there");
        timeout(SOON, watch.changed()).await.expect("Git is done");

        // One that somebody has left behind is no reason to wait forever.
        fs::write(&lock, "").expect("a file");
        let file = fs::File::options().write(true).open(&lock).expect("the same file");
        file.set_modified(SystemTime::now() - 2 * STALE).expect("another time");
        fs::write(root.join("work/src/a.ts"), "let a = 1;").expect("a file");
        timeout(SOON, watch.changed()).await.expect("nobody waits for that");
        drop(watch);
        fs::remove_dir_all(&root).expect("nobody else needs it");
    }

    #[test]
    fn a_worktree_has_its_lock_elsewhere() {
        let root = folder("worktree", &["repo/.git/worktrees/b/HEAD", "b/a.ts"]);
        let git = root.join("repo/.git/worktrees/b");
        fs::write(root.join("b/.git"), format!("gitdir: {git}\n")).expect("a file");
        assert_eq!(lock_of(root.join("b").as_std_path()), Some(git.join("index.lock").into()));
        fs::write(root.join("b/.git"), "gitdir: ../repo/.git/worktrees/b").expect("a file");
        let lock = lock_of(root.join("b").as_std_path()).expect("a lock");
        assert!(lock.ends_with("b/../repo/.git/worktrees/b/index.lock"), "{}", lock.display());
        fs::remove_dir_all(&root).expect("nobody else needs it");
    }
}
