use std::borrow::Borrow;
use std::fmt;
use std::io;
use std::path::Path;

use camino::{Utf8Path, Utf8PathBuf};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use plat_model::Name;

/// A file inside the workspace: relative to its root, with `/` on every platform.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct RelPath(Name);

impl RelPath {
    pub fn new(path: impl Into<Name>) -> Self {
        RelPath(path.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Borrow<str> for RelPath {
    fn borrow(&self) -> &str {
        &self.0
    }
}

/// Where a URI from a server leads.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Place {
    Inside(RelPath),
    /// Another package, the standard library, or something that is not a file.
    Outside(Name),
}

/// The folder being analysed. Translates between its paths and URIs.
///
/// Servers disagree on how to spell the same file, for example `file:///C:/a`
/// and `file:///c%3A/a`, so URIs are never compared as text.
#[derive(Clone, Debug)]
pub struct Workspace {
    root: Utf8PathBuf,
    /// The root in the normal form of [`to_slashes`], ending in `/`.
    prefix: String,
}

/// Everything except the characters RFC 3986 allows in a path without escaping.
const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~')
    .remove(b'/')
    .remove(b'!')
    .remove(b'$')
    .remove(b'&')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')')
    .remove(b'*')
    .remove(b'+')
    .remove(b',')
    .remove(b';')
    .remove(b'=')
    .remove(b':')
    .remove(b'@');

impl Workspace {
    /// Resolves links and, on Windows, the real spelling of the path.
    pub fn new(root: &Path) -> io::Result<Self> {
        let root = Utf8PathBuf::from_path_buf(dunce::canonicalize(root)?).map_err(|path| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} is not valid Unicode", path.display()),
            )
        })?;
        let mut prefix = to_slashes(&root);
        if !prefix.ends_with('/') {
            prefix.push('/');
        }
        Ok(Workspace { root, prefix })
    }

    pub fn root(&self) -> &Utf8Path {
        &self.root
    }

    pub fn root_uri(&self) -> String {
        folder_uri(&self.root)
    }

    pub fn uri(&self, file: &RelPath) -> String {
        uri(&format!("{}{file}", self.prefix))
    }

    pub fn path(&self, file: &RelPath) -> Utf8PathBuf {
        self.root.join(file.as_str())
    }

    /// Where a path leads in the end, if it takes links. `None` for places that are not inside.
    pub fn follow(&self, path: &Utf8Path) -> Option<RelPath> {
        let path = Utf8PathBuf::from_path_buf(dunce::canonicalize(path).ok()?).ok()?;
        to_slashes(&path).strip_prefix(&self.prefix).map(RelPath::new)
    }

    pub fn locate(&self, uri: &str) -> Place {
        path_of(uri)
            .and_then(|path| path.strip_prefix(&self.prefix).map(RelPath::new))
            .map_or_else(|| Place::Outside(uri.into()), Place::Inside)
    }
}

/// `C:\dir\file` becomes `/C:/dir/file`, with the drive letter in upper case.
/// Unix paths stay as they are.
fn to_slashes(path: &Utf8Path) -> String {
    let path = path.as_str();
    match path.as_bytes() {
        [drive, b':', ..] if cfg!(windows) => {
            format!("/{}{}", drive.to_ascii_uppercase() as char, path[1..].replace('\\', "/"))
        }
        _ => path.to_owned(),
    }
}

pub(crate) fn folder_uri(path: &Utf8Path) -> String {
    uri(to_slashes(path).trim_end_matches('/'))
}

fn uri(path: &str) -> String {
    format!("file://{}", utf8_percent_encode(path, ESCAPED))
}

/// The inverse of [`uri`], for any spelling a server may use.
fn path_of(uri: &str) -> Option<String> {
    let path = uri.strip_prefix("file://")?;
    let path = percent_decode_str(path).decode_utf8().ok()?;
    match path.as_bytes() {
        [b'/', drive, b':', ..] if cfg!(windows) => {
            Some(format!("/{}{}", drive.to_ascii_uppercase() as char, &path[2..]))
        }
        _ => Some(path.into_owned()),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn workspace(root: &str) -> Workspace {
        let root = Utf8PathBuf::from(root);
        let prefix = to_slashes(&root) + "/";
        Workspace { root, prefix }
    }

    const ROOT: &str =
        if cfg!(windows) { r"c:\Users\Zoë\my repo#1" } else { "/home/zoë/my repo#1" };

    proptest! {
        #[test]
        fn uris_round_trip(path in r"[^/\\\x00]{1,12}(/[^/\\\x00]{1,12}){0,3}") {
            let (workspace, file) = (workspace(ROOT), RelPath::new(path));
            let uri = workspace.uri(&file);
            prop_assert!(uri.is_ascii(), "{}", uri);
            prop_assert_eq!(workspace.locate(&uri), Place::Inside(file));
        }
    }

    #[test]
    fn a_uri_is_what_servers_expect() {
        let uri = workspace(ROOT).uri(&RelPath::new("src/a b.rs"));
        let start = if cfg!(windows) { "file:///C:/Users/" } else { "file:///home/" };
        assert!(uri.starts_with(start) && uri.ends_with("my%20repo%231/src/a%20b.rs"), "{uri}");
    }

    #[test]
    #[cfg(windows)]
    fn every_spelling_of_a_drive_is_the_same_place() {
        let workspace = workspace(r"C:\repo");
        for uri in [
            "file:///C:/repo/a.rs",
            "file:///c:/repo/a.rs",
            "file:///c%3A/repo/a.rs",
            "file:///C%3a/repo/a.rs",
        ] {
            assert_eq!(workspace.locate(uri), Place::Inside(RelPath::new("a.rs")), "{uri}");
        }
    }

    #[test]
    fn neighbours_and_other_schemes_are_outside() {
        let workspace = workspace(ROOT);
        let sibling = workspace.root_uri() + "-old/a.rs";
        for uri in
            [sibling.as_str(), "bundled:///libs/lib.d.ts", "file:///elsewhere/a.rs", "nonsense"]
        {
            assert_eq!(workspace.locate(uri), Place::Outside(uri.into()));
        }
    }
}
