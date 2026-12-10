use crate::{Error, Result, Storage};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::{self, DirBuilder, File, Metadata, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(super) struct LockedStorage<'a> {
    pub(super) storage: &'a Storage,
    _locks: Vec<File>,
}

pub(super) fn lock_credential_state(storage: &Storage) -> Result<File> {
    create_directory(&storage.data)?;
    let directory = storage.data.join("credentials");
    create_directory(&directory)?;
    lock_file(&directory.join(".active.json.sesh.lock"))
}

impl<'a> LockedStorage<'a> {
    pub(super) fn acquire(storage: &'a Storage) -> Result<Self> {
        let mut directories = Vec::new();
        for root in [&storage.sessions, &storage.data] {
            create_directory(root)?;
            directories.push(at(root, fs::canonicalize(root))?);
        }
        directories.sort();
        directories.dedup();
        let mut locks = Vec::with_capacity(directories.len());
        for directory in directories {
            locks.push(lock_file(&directory.join(".sesh.lock"))?);
        }
        Ok(Self {
            storage,
            _locks: locks,
        })
    }
}

impl Storage {
    pub(super) fn data_path(&self, directory: &str) -> PathBuf {
        self.data.join(directory)
    }

    fn check_directories(&self, path: &Path) -> Result<()> {
        for directory in path.ancestors() {
            self.check_directory(directory)?;
            if directory == self.sessions || directory == self.data {
                break;
            }
        }
        Ok(())
    }

    fn check_directory(&self, path: &Path) -> Result<()> {
        verify_type(path, Metadata::is_dir).map(|_| ())
    }

    pub(super) fn json_files(&self, directory: &Path) -> Result<Vec<PathBuf>> {
        let mut paths = Vec::new();
        self.collect_json_files(directory, &mut paths)?;
        paths.sort();
        Ok(paths)
    }

    pub(super) fn collect_json_files(
        &self,
        directory: &Path,
        paths: &mut Vec<PathBuf>,
    ) -> Result<()> {
        self.check_directories(directory)?;
        let Some(entries) = optional(directory, fs::read_dir(directory))? else {
            return Ok(());
        };
        for entry in entries {
            let entry = at(directory, entry)?;
            let path = entry.path();
            let kind = at(&path, entry.file_type())?;
            if kind.is_dir() {
                self.collect_json_files(&path, paths)?;
            } else if kind.is_file() && entry.file_name().to_string_lossy().ends_with(".json") {
                paths.push(path);
            }
        }
        Ok(())
    }

    fn contents(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        self.check_directories(parent(path))?;
        if !regular_file(path)? {
            return Ok(None);
        }
        optional(path, fs::read(path))
    }

    pub(super) fn read<T: DeserializeOwned>(&self, path: &Path) -> Result<Option<T>> {
        self.contents(path)?
            .map(|bytes| serde_json::from_slice(&bytes).map_err(|source| json_error(path, source)))
            .transpose()
    }

    pub(super) fn read_optional_record<T: DeserializeOwned>(
        &self,
        path: &Path,
    ) -> Result<Option<T>> {
        match self.read(path) {
            Err(Error::Json { .. } | Error::Io { .. }) if self.tolerant_reads => Ok(None),
            result => result,
        }
    }
}

impl LockedStorage<'_> {
    fn prepare_write(&self, path: &Path) -> Result<()> {
        self.storage.check_directories(parent(path))?;
        regular_file(path)?;
        create_directory(parent(path))
    }

    pub(super) fn write<T: Serialize>(&self, path: &Path, value: &T) -> Result<()> {
        let bytes = encode(path, value)?;
        self.prepare_write(path)?;
        replace(stage(path, &bytes)?, path)
    }

    pub(super) fn remove(&self, path: &Path) -> Result<()> {
        self.storage.check_directories(parent(path))?;
        if regular_file(path)? {
            optional(path, fs::remove_file(path))?;
        }
        Ok(())
    }

    pub(super) fn commit(&self, changes: Vec<Change>) -> Result<()> {
        // Stage both replacements and rollback copies before touching live files.
        // A full disk or unwritable directory then fails before any commit.
        let mut prepared = Vec::with_capacity(changes.len());
        for Change { path, contents } in changes {
            let original = self.storage.contents(&path)?;
            if original.is_none() && contents.is_none() {
                continue;
            }
            if contents.is_some() {
                self.prepare_write(&path)?;
            }
            let replacement = contents.map(|bytes| stage(&path, &bytes)).transpose()?;
            let backup = original.map(|bytes| stage(&path, &bytes)).transpose()?;
            prepared.push((path, replacement, backup));
        }

        let mut applied = Vec::with_capacity(prepared.len());
        for (path, replacement, backup) in prepared {
            if let Err(operation) = apply(replacement, &path) {
                let restoration: Vec<_> = applied
                    .into_iter()
                    .rev()
                    .filter_map(|(path, backup): (PathBuf, _)| apply(backup, &path).err())
                    .collect();
                return if restoration.is_empty() {
                    Err(operation)
                } else {
                    Err(Error::Rollback {
                        operation: Box::new(operation),
                        restoration,
                    })
                };
            }
            applied.push((path, backup));
        }
        Ok(())
    }
}

fn lock_file(path: &Path) -> Result<File> {
    regular_file(path)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = at(path, options.open(path))?;
    at(path, lock.lock())?;
    Ok(lock)
}

pub(super) struct Change {
    path: PathBuf,
    contents: Option<Vec<u8>>,
}

impl Change {
    pub(super) fn write<T: Serialize>(path: PathBuf, value: &T) -> Result<Self> {
        Ok(Self {
            contents: Some(encode(&path, value)?),
            path,
        })
    }

    pub(super) fn remove(path: PathBuf) -> Self {
        Self {
            path,
            contents: None,
        }
    }
}

fn parent(path: &Path) -> &Path {
    path.parent().expect("storage paths always have parents")
}

fn verify_type(path: &Path, matches: impl FnOnce(&Metadata) -> bool) -> Result<bool> {
    match optional(path, fs::symlink_metadata(path))? {
        Some(metadata) if matches(&metadata) => Ok(true),
        Some(_) => Err(Error::UnsafePath(path.to_owned())),
        None => Ok(false),
    }
}

fn regular_file(path: &Path) -> Result<bool> {
    verify_type(path, Metadata::is_file)
}

fn create_directory(path: &Path) -> Result<()> {
    if !verify_type(path, Metadata::is_dir)? {
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        at(path, builder.create(path))?;
        verify_type(path, Metadata::is_dir)?;
    }
    Ok(())
}

fn encode<T: Serialize>(path: &Path, value: &T) -> Result<Vec<u8>> {
    serde_json::to_vec_pretty(value).map_err(|source| json_error(path, source))
}

fn json_error(path: &Path, source: serde_json::Error) -> Error {
    Error::Json {
        path: path.to_owned(),
        source,
    }
}

pub(super) fn stage(path: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let mut temporary = at(path, NamedTempFile::new_in(parent(path)))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        at(
            path,
            temporary
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o600)),
        )?;
    }
    at(path, temporary.write_all(bytes))?;
    at(path, temporary.as_file().sync_all())?;
    Ok(temporary)
}

pub(super) fn replace(temporary: NamedTempFile, path: &Path) -> Result<()> {
    at(
        path,
        temporary.persist(path).map_err(|failure| failure.error),
    )?;
    Ok(())
}

fn apply(replacement: Option<NamedTempFile>, path: &Path) -> Result<()> {
    match replacement {
        Some(temporary) => replace(temporary, path),
        None => at(path, fs::remove_file(path)),
    }
}

fn at<T>(path: &Path, result: io::Result<T>) -> Result<T> {
    result.map_err(|source| Error::Io {
        path: path.to_owned(),
        source,
    })
}

fn optional<T>(path: &Path, result: io::Result<T>) -> Result<Option<T>> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        result => at(path, result).map(Some),
    }
}
