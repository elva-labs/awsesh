use std::fs::{self, File};
use std::future::Future;
use std::io::{self, Write};
use std::path::PathBuf;

use async_lock::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tempfile::NamedTempFile;

use crate::{
    Error, ProfileBinding, read_profile_bindings, validate_profile_bindings,
    validate_unique_profile_accounts,
};

static GROUP_CHANGES: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProfileGroup {
    pub name: String,
    pub profiles: Vec<ProfileBinding>,
}

/// File-backed access sets in the same format as the TypeScript SDK.
pub struct ProfileGroups {
    directory: PathBuf,
}

impl ProfileGroups {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    pub fn get(&self, name: &str) -> Result<Option<ProfileGroup>, Error> {
        self.read_group(&file_name(name)?)
    }

    pub fn list(&self) -> Result<Vec<ProfileGroup>, Error> {
        let Some(entries) = ignore_missing(fs::read_dir(&self.directory))? else {
            return Ok(Vec::new());
        };
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_file()
                && let Ok(name) = entry.file_name().into_string()
                && name.starts_with("group-")
                && name.ends_with(".json")
            {
                files.push(name);
            }
        }
        files.sort_unstable();
        let mut groups = Vec::with_capacity(files.len());
        for file in files {
            if let Some(group) = self.read_group(&file)? {
                groups.push(group);
            }
        }
        Ok(groups)
    }

    /// Validate and resolve all nonempty bindings before replacing the group atomically.
    /// The resolver's successful output is ignored; the original bindings are stored.
    pub async fn save<'profiles, T, F>(
        &self,
        name: &str,
        profiles: &'profiles [ProfileBinding],
        resolve: impl FnOnce(&'profiles [ProfileBinding]) -> F,
    ) -> Result<(), Error>
    where
        F: Future<Output = Result<T, Error>>,
    {
        file_name(name)?;
        validate_profile_bindings(profiles, true)?;
        let _change = GROUP_CHANGES.lock().await;
        self.check_members(name, profiles)?;
        if !profiles.is_empty() {
            resolve(profiles).await?;
        }
        let _lock = self.lock_directory()?;
        self.check_members(name, profiles)?;
        self.write_group(name, profiles)
    }

    /// Create a new group or replace an unchanged original, including a rename.
    pub async fn save_checked<'profiles, T, F>(
        &self,
        name: &str,
        profiles: &'profiles [ProfileBinding],
        original: Option<&ProfileGroup>,
        resolve: impl FnOnce(&'profiles [ProfileBinding]) -> F,
    ) -> Result<(), Error>
    where
        F: Future<Output = Result<T, Error>>,
    {
        file_name(name)?;
        validate_profile_bindings(profiles, true)?;
        let _change = GROUP_CHANGES.lock().await;
        let check = || {
            if let Some(original) = original {
                self.check_original(original)?;
            }
            if !original.is_some_and(|group| group.name == name) && self.get(name)?.is_some() {
                return Err(Error::GroupExists(name.to_owned()));
            }
            self.check_members(name, profiles)
        };
        check()?;
        if !profiles.is_empty() {
            resolve(profiles).await?;
        }
        let _lock = self.lock_directory()?;
        check()?;
        self.write_group(name, profiles)?;
        if let Some(original) = original.filter(|group| group.name != name)
            && let Err(error) = fs::remove_file(self.directory.join(file_name(&original.name)?))
        {
            fs::remove_file(self.directory.join(file_name(name)?)).map_err(|_| {
                Error::RenameRollback {
                    original: original.name.clone(),
                    replacement: name.to_owned(),
                }
            })?;
            return Err(error.into());
        }
        Ok(())
    }

    fn check_members(&self, name: &str, profiles: &[ProfileBinding]) -> Result<(), Error> {
        let previous = self.get(name)?;
        validate_unique_profile_accounts(
            profiles,
            previous
                .as_ref()
                .map_or(&[], |group| group.profiles.as_slice()),
        )
    }

    fn check_original(&self, original: &ProfileGroup) -> Result<(), Error> {
        if self.get(&original.name)?.as_ref() == Some(original) {
            Ok(())
        } else {
            Err(Error::GroupChanged(original.name.clone()))
        }
    }

    fn lock_directory(&self) -> Result<File, Error> {
        fs::create_dir_all(&self.directory)?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.directory.join(".access-sets.lock"))?;
        file.lock()?;
        Ok(file)
    }

    fn write_group(&self, name: &str, profiles: &[ProfileBinding]) -> Result<(), Error> {
        let target = self.directory.join(file_name(name)?);

        #[derive(Serialize)]
        struct GroupDefinition<'a> {
            name: &'a str,
            profiles: &'a [ProfileBinding],
        }

        let mut temporary = NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer_pretty(&mut temporary, &GroupDefinition { name, profiles })?;
        temporary.write_all(b"\n")?;
        temporary.persist(target).map_err(|error| error.error)?;
        Ok(())
    }

    pub async fn remove(&self, name: &str) -> Result<(), Error> {
        let target = self.directory.join(file_name(name)?);
        let _change = GROUP_CHANGES.lock().await;
        if !self.directory.try_exists()? {
            return Ok(());
        }
        let _lock = self.lock_directory()?;
        ignore_missing(fs::remove_file(target))?;
        Ok(())
    }

    pub async fn remove_checked(&self, name: &str, original: &ProfileGroup) -> Result<(), Error> {
        if name != original.name {
            return Err(Error::OriginalNameMismatch);
        }
        let target = self.directory.join(file_name(name)?);
        let _change = GROUP_CHANGES.lock().await;
        let _lock = self.lock_directory()?;
        self.check_original(original)?;
        fs::remove_file(target)?;
        Ok(())
    }

    fn read_group(&self, file: &str) -> Result<Option<ProfileGroup>, Error> {
        let Some(input) = ignore_missing(File::open(self.directory.join(file)))? else {
            return Ok(None);
        };
        let value = serde_json::from_reader(io::BufReader::new(input))?;
        if let Value::Object(mut group) = value
            && let Some(Value::String(name)) = group.remove("name")
            && file_name(&name)? == file
            && let Some(profiles) = group.remove("profiles")
        {
            return Ok(Some(ProfileGroup {
                name,
                profiles: read_profile_bindings(profiles, true)?,
            }));
        }
        Err(Error::InvalidGroupFile(file.to_owned()))
    }
}

fn file_name(name: &str) -> Result<String, Error> {
    if !(1..=128).contains(&name.len())
        || !name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
    {
        return Err(Error::InvalidGroupName);
    }
    Ok(format!("group-{name}.json"))
}

fn ignore_missing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
