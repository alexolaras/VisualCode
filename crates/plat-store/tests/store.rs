//! Saves maps and loads them again, also from files that are not what they should be.

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use plat_model::{H128, LangId};
use plat_store::{Saved, SavedBlock, SavedFile, SavedSearch, Store, StoreError};
use rusqlite::Connection;

/// An empty folder for the files of one test.
fn maps(test: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = fs::remove_dir_all(&folder);
    folder
}

fn store(maps: &Path) -> Store {
    Store::new(maps, Path::new("/code/shop"))
}

/// The only file in a folder.
fn file(maps: &Path) -> PathBuf {
    let files: Vec<_> = fs::read_dir(maps).unwrap().map(|entry| entry.unwrap().path()).collect();
    let [file] = files.as_slice() else { panic!("one file, and nothing beside it: {files:?}") };
    file.clone()
}

fn block(key: &str, container: Option<u32>, place: Option<(i32, i32)>) -> SavedBlock {
    SavedBlock { key: key.into(), container, place, gone: None }
}

fn shop() -> Saved {
    Saved {
        blocks: vec![
            block("typescript:``:", None, None),
            block("typescript:shop:", Some(0), Some((0, 0))),
            block("typescript:shop:`main.ts`/", Some(1), Some((8, 160))),
            SavedBlock {
                gone: Some(20_812),
                ..block("typescript:shop:`Größe 'x'.ts`/", Some(1), Some((304, 0)))
            },
        ],
        files: vec![
            SavedFile {
                path: "main.ts".into(),
                fingerprint: H128::of(b"main"),
                resolved: 3,
                failed: 1,
                links: vec![(0, 1), (0, 2), (7, 2)],
            },
            SavedFile {
                path: "empty.ts".into(),
                fingerprint: H128::of(b"empty"),
                resolved: 0,
                failed: 0,
                links: vec![],
            },
        ],
        searches: vec![
            SavedSearch { lang: LangId::CSharp, setup: H128::of(b"c"), problems: vec![] },
            SavedSearch {
                lang: LangId::TypeScript,
                setup: H128::of(b"ts"),
                problems: vec!["second\nline".into(), "first".into()],
            },
        ],
    }
}

#[test]
fn what_is_saved_comes_back() {
    let maps = maps("comes-back");
    let store = store(&maps);
    assert_eq!(store.load().unwrap(), Saved::default());
    assert!(!maps.exists(), "looking must not leave anything behind");

    store.save(&shop()).unwrap();
    assert_eq!(store.load().unwrap(), shop());
    // A new state replaces the old one.
    let mut later = shop();
    later.blocks.pop();
    later.files.remove(0);
    later.searches.pop();
    store.save(&later).unwrap();
    assert_eq!(store.load().unwrap(), later);
    // Without the journals that SQLite needs while it works.
    let name = file(&maps).file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("shop-") && name.ends_with(".sqlite"), "{name}");
}

#[test]
fn folders_with_the_same_name_have_their_own_files() {
    let maps = maps("same-name");
    let [first, second] = ["/first/shop", "/second/shop"].map(|at| Store::new(&maps, at.as_ref()));
    first.save(&shop()).unwrap();
    assert_eq!(second.load().unwrap(), Saved::default());
    second.save(&Saved::default()).unwrap();
    assert_eq!(first.load().unwrap(), shop());
}

type Damage<'a> = &'a dyn Fn(&Path);

#[test]
fn a_damaged_file_is_put_aside() {
    let overwrite = |file: &Path| fs::write(file, "this is no database, ".repeat(400)).unwrap();
    let garble = |file: &Path| {
        // The first page says that it is a database. The others are wrong.
        let mut bytes = fs::read(file).unwrap();
        bytes[4096..].fill(0xa5);
        fs::write(file, bytes).unwrap();
    };
    let sql = |statement: &'static str| {
        move |file: &Path| Connection::open(file).unwrap().execute_batch(statement).unwrap()
    };
    let damages: [(&str, Damage); 6] = [
        ("overwritten", &overwrite),
        ("garbled", &garble),
        ("no-table", &sql("DROP TABLE links")),
        ("no-such-container", &sql("UPDATE blocks SET container = 99 WHERE id = 2")),
        ("no-such-block", &sql("UPDATE links SET block = 99 WHERE site = 7")),
        ("short-hash", &sql("UPDATE files SET fingerprint = x'00'")),
    ];
    for (name, damage) in damages {
        let maps = maps(&format!("damaged-{name}"));
        let store = store(&maps);
        store.save(&shop()).unwrap();
        damage(&file(&maps));
        let Err(StoreError::Damaged(aside)) = store.load() else { panic!("{name} went unnoticed") };
        assert_eq!(file(&maps), aside, "{name}");
        // From here on, it is like the first time.
        assert_eq!(store.load().unwrap(), Saved::default(), "{name}");
        store.save(&shop()).unwrap();
        assert_eq!(store.load().unwrap(), shop(), "{name}");
    }
}

#[test]
fn a_file_from_a_newer_version_is_left_alone() {
    let maps = maps("newer");
    let store = store(&maps);
    store.save(&shop()).unwrap();
    let file = file(&maps);
    Connection::open(&file).unwrap().pragma_update(None, "user_version", 1000).unwrap();
    let before = fs::read(&file).unwrap();
    assert!(matches!(store.load(), Err(StoreError::Newer)));
    assert!(matches!(store.save(&Saved::default()), Err(StoreError::Newer)));
    assert_eq!(fs::read(&file).unwrap(), before);
}

/// Two windows can show the same folder.
#[test]
fn several_can_save_at_once() {
    let maps = maps("at-once");
    let store = store(&maps);
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..5 {
                    store.save(&shop()).unwrap();
                    assert_eq!(store.load().unwrap(), shop());
                }
            });
        }
    });
}
