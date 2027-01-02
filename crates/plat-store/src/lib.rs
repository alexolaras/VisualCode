//! Keeps what should survive a restart: where the blocks of a map are, and where the references in
//! the code lead.
//!
//! There is one SQLite file for each folder with source code. All of them are in a folder of the
//! program, never in the one they are about.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use plat_model::{H128, LangId};
use rusqlite::types::Type;
use rusqlite::{Connection, ErrorCode, OpenFlags, Row, Transaction, TransactionBehavior};

/// Everything that is saved about one folder.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Saved {
    /// Those on the map, and those that were on it lately. Others refer to them by position.
    pub blocks: Vec<SavedBlock>,
    pub files: Vec<SavedFile>,
    pub searches: Vec<SavedSearch>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SavedBlock {
    /// The text form of its symbol key.
    pub key: String,
    /// The block it is in.
    pub container: Option<u32>,
    /// Where it is in there, as x and y. `None` if that is not settled yet.
    pub place: Option<(i32, i32)>,
    /// The day on which it was found to be gone, counted from the start of 1970. `None` if it is
    /// still there.
    pub gone: Option<u32>,
}

/// What a language server has found in one file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SavedFile {
    /// Relative to the folder, with forward slashes.
    pub path: String,
    /// Tells whether the file is still what the server has seen.
    pub fingerprint: H128,
    /// References that are known to lead somewhere, on the map or outside.
    pub resolved: u32,
    /// References that the server did not manage to look up.
    pub failed: u32,
    /// References that lead to a block: which one it is in the file, and the block.
    pub links: Vec<(u32, u32)>,
}

/// The last search that a language server has finished.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SavedSearch {
    pub lang: LangId,
    /// Stands for everything besides the source files that the results depend on.
    pub setup: H128,
    /// What the server said was wrong.
    pub problems: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the file was damaged. It is now called {}", .0.display())]
    Damaged(PathBuf),
    #[error("it comes from a newer version of this program")]
    Newer,
    #[error(transparent)]
    File(#[from] io::Error),
    #[error(transparent)]
    Database(#[from] rusqlite::Error),
}

/// What turns each version of the file into the next one. The first makes a new file. Never change
/// one that people have used already.
const STEPS: [&str; 1] = ["
    CREATE TABLE about (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;
    CREATE TABLE blocks (
        id INTEGER PRIMARY KEY,
        key TEXT NOT NULL,
        container INTEGER,
        x INTEGER,
        y INTEGER,
        gone INTEGER
    ) STRICT;
    CREATE TABLE files (
        id INTEGER PRIMARY KEY,
        path TEXT NOT NULL,
        fingerprint BLOB NOT NULL,
        resolved INTEGER NOT NULL,
        failed INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE links (
        file INTEGER NOT NULL,
        site INTEGER NOT NULL,
        block INTEGER NOT NULL,
        PRIMARY KEY (file, site, block)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE searches (lang TEXT PRIMARY KEY, setup BLOB NOT NULL) STRICT, WITHOUT ROWID;
    CREATE TABLE problems (
        lang TEXT NOT NULL,
        position INTEGER NOT NULL,
        text TEXT NOT NULL,
        PRIMARY KEY (lang, position)
    ) STRICT, WITHOUT ROWID;
"];

/// The file for one folder.
#[derive(Clone, Debug)]
pub struct Store {
    file: PathBuf,
    folder: String,
}

impl Store {
    /// `folder` is where the source code is, always spelled the same way. `maps` is where the files
    /// of all folders are. Neither has to exist, and nothing is created yet.
    pub fn new(maps: &Path, folder: &Path) -> Store {
        let path = folder.to_string_lossy().into_owned();
        // The name is for people who look into the folder. The number tells folders apart that are
        // called the same.
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        let name: String = name.chars().take(60).collect();
        let number = H128::of(path.as_bytes()).to_string();
        let file = maps.join(format!("{name}-{}.sqlite", &number[..16]));
        Store { file, folder: path }
    }

    /// What was saved last. Nothing, if there is no file yet.
    ///
    /// A damaged file is put aside, so that the next save makes a new one.
    pub fn load(&self) -> Result<Saved, StoreError> {
        if !self.file.exists() {
            return Ok(Saved::default());
        }
        // The connection has to be closed before the file can be moved.
        self.open(OpenFlags::empty()).and_then(|mut db| Ok(read(&db.transaction()?)?)).map_err(
            |error| match error {
                StoreError::Database(error) if is_damage(&error) => {
                    let aside = self.file.with_extension("damaged");
                    match fs::rename(&self.file, &aside) {
                        Ok(()) => StoreError::Damaged(aside),
                        Err(error) => error.into(),
                    }
                }
                error => error,
            },
        )
    }

    /// Replaces everything that was saved before. If this fails, the old state stays as it was.
    pub fn save(&self, saved: &Saved) -> Result<(), StoreError> {
        if let Some(maps) = self.file.parent() {
            fs::create_dir_all(maps)?;
        }
        let mut db = self.open(OpenFlags::SQLITE_OPEN_CREATE)?;
        let change = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        write(&change, saved)?;
        let folder = "INSERT OR REPLACE INTO about VALUES ('folder', ?1)";
        change.execute(folder, [&self.folder])?;
        Ok(change.commit()?)
    }

    /// Opens the file and brings it to the latest version.
    fn open(&self, more: OpenFlags) -> Result<Connection, StoreError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX | more;
        let mut db = Connection::open_with_flags(&self.file, flags)?;
        let version = |db: &Connection| {
            db.pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
        };
        let latest = STEPS.len() as u32;
        if version(&db)? == latest {
            return Ok(db);
        }
        // Another window may be doing the same. Whoever comes second finds it done.
        let change = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let missing = STEPS.get(version(&change)? as usize..).ok_or(StoreError::Newer)?;
        for step in missing {
            change.execute_batch(step)?;
        }
        change.pragma_update(None, "user_version", latest)?;
        change.commit()?;
        Ok(db)
    }
}

/// Whether the file does not hold what it should, as opposed to being out of reach for now.
fn is_damage(error: &rusqlite::Error) -> bool {
    use rusqlite::Error;
    match error {
        Error::SqliteFailure(failure, _) => matches!(
            failure.code,
            // The last one is what a missing table causes.
            ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase | ErrorCode::Unknown
        ),
        Error::SqlInputError { .. }
        | Error::FromSqlConversionFailure(..)
        | Error::IntegralValueOutOfRange(..)
        | Error::InvalidColumnType(..) => true,
        _ => false,
    }
}

fn read(db: &Transaction) -> rusqlite::Result<Saved> {
    let mut blocks = Vec::new();
    each(db, "SELECT id, key, container, x, y, gone FROM blocks ORDER BY id", |row| {
        expect(row, 0, blocks.len())?;
        let place = row.get::<_, Option<i32>>(3)?.zip(row.get(4)?);
        blocks.push(SavedBlock {
            key: row.get(1)?,
            container: row.get(2)?,
            place,
            gone: row.get(5)?,
        });
        Ok(())
    })?;
    let count = blocks.len() as u32;
    if blocks.iter().any(|block| block.container.is_some_and(|container| container >= count)) {
        return Err(rusqlite::Error::IntegralValueOutOfRange(2, count.into()));
    }

    let mut files = Vec::new();
    each(db, "SELECT id, path, fingerprint, resolved, failed FROM files ORDER BY id", |row| {
        expect(row, 0, files.len())?;
        files.push(SavedFile {
            path: row.get(1)?,
            fingerprint: H128::from_bytes(row.get(2)?),
            resolved: row.get(3)?,
            failed: row.get(4)?,
            links: Vec::new(),
        });
        Ok(())
    })?;
    each(db, "SELECT file, site, block FROM links ORDER BY file, site, block", |row| {
        let (file, block): (u32, u32) = (row.get(0)?, row.get(2)?);
        let file = files.get_mut(file as usize).filter(|_| block < count);
        let file = file.ok_or(rusqlite::Error::IntegralValueOutOfRange(2, block.into()))?;
        file.links.push((row.get(1)?, block));
        Ok(())
    })?;

    let mut searches: Vec<SavedSearch> = Vec::new();
    let lang = |row: &Row| {
        let name: String = row.get(0)?;
        Ok::<_, rusqlite::Error>(LangId::ALL.into_iter().find(|lang| lang.as_str() == name))
    };
    each(db, "SELECT lang, setup FROM searches", |row| {
        // Another version of this program may know more languages.
        if let Some(lang) = lang(row)? {
            let setup = H128::from_bytes(row.get(1)?);
            searches.push(SavedSearch { lang, setup, problems: Vec::new() });
        }
        Ok(())
    })?;
    each(db, "SELECT lang, text FROM problems ORDER BY lang, position", |row| {
        let lang = lang(row)?;
        if let Some(search) = searches.iter_mut().find(|search| Some(search.lang) == lang) {
            search.problems.push(row.get(1)?);
        }
        Ok(())
    })?;
    Ok(Saved { blocks, files, searches })
}

/// Calls a function for each row that a query finds.
fn each(
    db: &Transaction,
    query: &str,
    mut then: impl FnMut(&Row) -> rusqlite::Result<()>,
) -> rusqlite::Result<()> {
    let mut query = db.prepare(query)?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        then(row)?;
    }
    Ok(())
}

/// Others refer to the row by its number, so none may be missing before it.
fn expect(row: &Row, column: usize, number: usize) -> rusqlite::Result<()> {
    match row.get::<_, u32>(column)? {
        actual if actual as usize == number => Ok(()),
        _ => Err(rusqlite::Error::InvalidColumnType(column, "id".into(), Type::Integer)),
    }
}

fn write(db: &Transaction, Saved { blocks, files, searches }: &Saved) -> rusqlite::Result<()> {
    for table in ["blocks", "files", "links", "searches", "problems"] {
        db.execute(&format!("DELETE FROM {table}"), [])?;
    }
    let mut insert = db.prepare("INSERT INTO blocks VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
    for (id, SavedBlock { key, container, place, gone }) in (0_u32..).zip(blocks) {
        let (x, y) = place.unzip();
        insert.execute((id, key, container, x, y, gone))?;
    }
    let mut insert = db.prepare("INSERT INTO files VALUES (?1, ?2, ?3, ?4, ?5)")?;
    let mut link = db.prepare("INSERT INTO links VALUES (?1, ?2, ?3)")?;
    for (id, file) in (0_u32..).zip(files) {
        let SavedFile { path, fingerprint, resolved, failed, links } = file;
        insert.execute((id, path, fingerprint.as_bytes(), resolved, failed))?;
        for (site, block) in links {
            link.execute((id, site, block))?;
        }
    }
    let mut insert = db.prepare("INSERT INTO searches VALUES (?1, ?2)")?;
    let mut problem = db.prepare("INSERT INTO problems VALUES (?1, ?2, ?3)")?;
    for SavedSearch { lang, setup, problems } in searches {
        insert.execute((lang.as_str(), setup.as_bytes()))?;
        for (position, text) in (0_u32..).zip(problems) {
            problem.execute((lang.as_str(), position, text))?;
        }
    }
    Ok(())
}
