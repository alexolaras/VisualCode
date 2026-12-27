//! Small files with what the user has decided.

use std::path::Path;
use std::{fs, io};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// A file that is missing or damaged is an empty one. The user can decide again.
pub(crate) fn load<T: DeserializeOwned + Default>(file: &Path) -> T {
    let settings = fs::read(file).ok().and_then(|text| serde_json::from_slice(&text).ok());
    settings.unwrap_or_default()
}

pub(crate) fn save(file: &Path, settings: &impl Serialize) -> io::Result<()> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    // Written next to the old file first, so that a crash never leaves half of one.
    let fresh = file.with_extension("new");
    fs::write(&fresh, serde_json::to_vec_pretty(settings)?)?;
    fs::rename(fresh, file)
}
