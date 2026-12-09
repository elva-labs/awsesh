use crate::{Error, Result};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub(crate) fn io_error(path: &Path, source: io::Error) -> Error {
    Error::Io {
        path: path.into(),
        source,
    }
}

pub(crate) fn read_if_present(path: &Path) -> Result<Option<Vec<u8>>> {
    if !regular_file(path)? {
        return Ok(None);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    restrict_open(&mut options);
    let mut file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(path, error)),
    };
    check_open_file(path, &file)?;
    let mut contents = Vec::new();
    file.read_to_end(&mut contents)
        .map_err(|error| io_error(path, error))?;
    Ok(Some(contents))
}

fn check_type(path: &Path, valid: impl FnOnce(&fs::Metadata) -> bool) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if valid(&metadata) => Ok(true),
        Ok(_) => Err(Error::UnsafePath(path.into())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(path, error)),
    }
}

pub(crate) fn regular_file(path: &Path) -> Result<bool> {
    check_type(path, fs::Metadata::is_file)
}

pub(crate) fn directory(path: &Path) -> Result<bool> {
    check_type(path, fs::Metadata::is_dir)
}

fn check_open_file(path: &Path, file: &File) -> Result<()> {
    if !file
        .metadata()
        .map_err(|error| io_error(path, error))?
        .is_file()
    {
        return Err(Error::UnsafePath(path.into()));
    }
    Ok(())
}

fn restrict_open(_options: &mut OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        _options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        _options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
}

/// Canonicalize an explicit directory, even before its final components exist.
pub(crate) fn resolve_directory(path: &Path) -> Result<PathBuf> {
    match fs::canonicalize(path) {
        Ok(path) => {
            directory(&path)?;
            Ok(path)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if fs::symlink_metadata(path).is_ok() {
                return Err(Error::UnsafePath(path.into()));
            }
            let name = path.file_name().ok_or_else(|| io_error(path, error))?;
            Ok(resolve_directory(parent(path))?.join(name))
        }
        Err(error) => Err(io_error(path, error)),
    }
}

pub(crate) fn create_dir(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|error| io_error(path, error))
}

pub(crate) fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

pub(crate) fn canonicalize(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).map_err(|error| io_error(path, error))
}

pub(crate) fn lock_file(path: &Path) -> Result<File> {
    let mut name = OsString::from(".");
    name.push(path.file_name().unwrap_or(path.as_os_str()));
    name.push(".sesh.lock");
    lock_at(&parent(path).join(name))
}

pub(crate) fn lock_at(lock_path: &Path) -> Result<File> {
    regular_file(lock_path)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    restrict_open(&mut options);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    // Keep the sidecar inode stable across replacements and process exits.
    let file = options
        .open(lock_path)
        .map_err(|error| io_error(lock_path, error))?;
    check_open_file(lock_path, &file)?;
    file.lock().map_err(|error| io_error(lock_path, error))?;
    Ok(file)
}

fn stage_private(path: &Path, contents: &[u8]) -> Result<tempfile::NamedTempFile> {
    let write = || -> io::Result<tempfile::NamedTempFile> {
        let mut temporary = tempfile::NamedTempFile::new_in(parent(path))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temporary
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        temporary.write_all(contents)?;
        temporary.as_file().sync_all()?;
        Ok(temporary)
    };
    write().map_err(|error| io_error(path, error))
}

fn replace(path: &Path, staged: tempfile::NamedTempFile) -> Result<()> {
    staged
        .persist(path)
        .map_err(|error| io_error(path, error.error))?;
    Ok(())
}

pub(crate) struct FileChange {
    path: PathBuf,
    backup: Option<tempfile::NamedTempFile>,
    updated: Vec<u8>,
}

impl FileChange {
    pub(crate) fn apply(
        path: PathBuf,
        original: Option<Vec<u8>>,
        updated: Vec<u8>,
    ) -> Result<Self> {
        let backup = original
            .as_deref()
            .map(|contents| stage_private(&path, contents))
            .transpose()?;
        let replacement = stage_private(&path, &updated)?;
        if read_if_present(&path)? != original {
            return Err(Error::Conflict(format!(
                "{} changed during the operation",
                path.display()
            )));
        }
        replace(&path, replacement)?;
        Ok(Self {
            path,
            backup,
            updated,
        })
    }

    fn restore(self) -> Result<()> {
        if read_if_present(&self.path)?.as_deref() != Some(self.updated.as_slice()) {
            return Err(Error::Conflict(format!(
                "{} changed after the write",
                self.path.display()
            )));
        }
        match self.backup {
            Some(backup) => replace(&self.path, backup),
            None => fs::remove_file(&self.path).map_err(|error| io_error(&self.path, error)),
        }
    }
}

pub(crate) fn rollback(operation: Error, changes: Vec<FileChange>) -> Error {
    let failures = changes
        .into_iter()
        .rev()
        .filter_map(|change| change.restore().err())
        .collect::<Vec<_>>();
    if failures.is_empty() {
        operation
    } else {
        Error::Rollback {
            operation: Box::new(operation),
            failures,
        }
    }
}
