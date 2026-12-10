use crate::{
    Error, Result,
    filesystem::{replace, stage},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// A directory of arbitrary keyed JSON documents, independent of workspace records.
pub struct JsonDirectory {
    directory: PathBuf,
}

impl JsonDirectory {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    fn path(&self, key: &str) -> PathBuf {
        self.directory
            .join(key.trim_start_matches(std::path::is_separator))
    }

    fn file(&self, key: &str) -> PathBuf {
        self.path(&format!("{key}.json"))
    }

    /// Return the original JSON text without normalizing numbers or property order.
    pub fn read_text(&self, key: &str) -> Result<Option<String>> {
        let path = self.file(key);
        Ok(optional(&path, fs::read(&path))?
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
    }

    pub fn write_text(&self, key: &str, text: &str, atomic: bool) -> Result<()> {
        let path = self.file(key);
        let parent = path.parent().unwrap_or(Path::new("."));
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        at(parent, fs::create_dir_all(parent))?;
        if atomic {
            replace(stage(&path, text.as_bytes())?, &path)
        } else {
            at(&path, fs::write(&path, text))
        }
    }

    pub fn exists(&self, key: &str) -> bool {
        self.file(key).exists()
    }

    pub fn remove(&self, key: &str) -> Result<()> {
        let path = self.file(key);
        optional(&path, fs::remove_file(&path)).map(drop)
    }

    pub fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let root = self.path(prefix);
        let mut pending = vec![(root, String::new())];
        let mut keys = Vec::new();
        while let Some((directory, prefix)) = pending.pop() {
            let Some(entries) = optional(&directory, fs::read_dir(&directory))? else {
                continue;
            };
            for entry in entries {
                let entry = at(&directory, entry)?;
                let name = entry.file_name();
                let key = format!("{prefix}{}", name.to_string_lossy());
                let kind = at(&entry.path(), entry.file_type())?;
                if kind.is_dir() {
                    pending.push((entry.path(), format!("{key}/")));
                } else if kind.is_file()
                    && let Some(key) = key.strip_suffix(".json")
                {
                    keys.push(key.to_owned());
                }
            }
        }
        keys.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
        Ok(keys)
    }
}

fn at<T>(path: &Path, value: io::Result<T>) -> Result<T> {
    value.map_err(|source| Error::Io {
        path: path.into(),
        source,
    })
}

fn optional<T>(path: &Path, value: io::Result<T>) -> Result<Option<T>> {
    match value {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        value => at(path, value).map(Some),
    }
}
