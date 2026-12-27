//! Which folders the user trusts.
//!
//! Language servers may run programs that they find in a folder. So none is started before the
//! user has said that this is all right.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::{fs, io};

use crate::settings;

pub(crate) struct Trust {
    /// Where the list is kept.
    file: PathBuf,
    /// As the system spells them, without links.
    folders: Mutex<BTreeSet<PathBuf>>,
    /// Trusted until the program ends.
    this_time: Option<PathBuf>,
}

impl Trust {
    /// A list that is missing or damaged is an empty one. The user will be asked again.
    pub(crate) fn load(file: PathBuf, this_time: Option<PathBuf>) -> Trust {
        Trust {
            folders: Mutex::new(settings::load(&file)),
            file,
            this_time: this_time.and_then(|folder| fs::canonicalize(folder).ok()),
        }
    }

    /// Whether the user trusts this folder. Being inside a trusted one is not enough: downloads
    /// often end up in a folder that people opened once.
    pub(crate) fn includes(&self, folder: &Path) -> bool {
        let Ok(folder) = fs::canonicalize(folder) else { return false };
        let folders = self.folders.lock().unwrap_or_else(PoisonError::into_inner);
        folders.contains(&folder) || self.this_time.as_ref() == Some(&folder)
    }

    /// Remembers that the user trusts this folder.
    pub(crate) fn add(&self, folder: &Path) -> io::Result<()> {
        let mut folders = self.folders.lock().unwrap_or_else(PoisonError::into_inner);
        folders.insert(fs::canonicalize(folder)?);
        settings::save(&self.file, &*folders)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_is_for_one_folder_and_lasts() {
        let home = std::env::temp_dir().join(format!("plat-trust-{}", std::process::id()));
        let [ours, inside, other] = ["ours", "ours/inside", "other"].map(|name| home.join(name));
        for folder in [&inside, &other] {
            fs::create_dir_all(folder).unwrap();
        }
        let list = home.join("settings/trusted.json");

        let trust = Trust::load(list.clone(), Some(other.clone()));
        assert!(!trust.includes(&ours) && trust.includes(&other));
        trust.add(&ours).unwrap();
        assert!(trust.includes(&ours) && !trust.includes(&inside));

        let later = Trust::load(list.clone(), None);
        assert!(later.includes(&home.join("other/../ours")) && !later.includes(&other));

        fs::write(&list, "[ damaged").unwrap();
        assert!(!Trust::load(list, None).includes(&ours));
        fs::remove_dir_all(home).unwrap();
    }
}
