use sesh_core::SnapshotPaths;
use sesh_storage::{Session, Storage};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(crate) struct Plan {
    source: PathBuf,
    contents: String,
    sessions: Vec<Session>,
    paths: SnapshotPaths,
}

pub(crate) struct Outcome {
    pub(crate) migrated: usize,
    pub(crate) errors: usize,
    backup: PathBuf,
}

impl Plan {
    pub(crate) fn load() -> Result<Option<Self>, String> {
        let config_file = env::var_os("AWS_CONFIG_FILE")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::home_dir().map(|home| home.join(".aws/config")))
            .ok_or("Cannot locate the legacy configuration directory")?;
        let directory = config_file.parent().ok_or("Invalid AWS config path")?;
        let source = directory.join("awsesh");
        let Some(contents) = read_regular(&source)? else {
            return Ok(None);
        };
        let sessions = parse_sessions(&contents);
        let paths = SnapshotPaths::from_environment()?;
        Ok(Some(Self {
            source,
            contents,
            sessions,
            paths,
        }))
    }

    pub(crate) fn should_prompt(&self) -> bool {
        !fs::read(self.paths.data_dir.join("kv.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|kv| kv["migration-checked"].as_bool() == Some(true))
            && !self.paths.data_dir.join("migration-checked").is_file()
    }

    pub(crate) fn mark_checked(&self) -> io::Result<()> {
        fs::create_dir_all(&self.paths.data_dir)?;
        fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.paths.data_dir.join("migration-checked"))?;
        Ok(())
    }

    pub(crate) fn apply(self, continue_after_error: bool) -> Result<Outcome, String> {
        let Self {
            source,
            contents,
            sessions,
            paths,
        } = self;
        if read_regular(&source)?.as_ref() != Some(&contents) {
            return Err("The old configuration changed. Run migration again.".into());
        }
        let backup = source.with_extension("bak");
        if let Some(previous) = read_regular(&backup)? {
            if previous != contents {
                return Err("The migration backup already exists with different contents.".into());
            }
        } else {
            let directory = source.parent().ok_or("Invalid AWS config path")?;
            let mut temporary =
                tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
            temporary
                .write_all(contents.as_bytes())
                .and_then(|()| temporary.as_file().sync_all())
                .map_err(|error| error.to_string())?;
            temporary
                .persist_noclobber(&backup)
                .map_err(|error| error.error.to_string())?;
        }
        let storage = Storage::new(paths.config_dir, paths.data_dir);
        let mut outcome = Outcome {
            migrated: 0,
            errors: 0,
            backup,
        };
        for session in &sessions {
            let result = if continue_after_error {
                storage.create_session(session)
            } else {
                storage.save_session(session, None)
            };
            match result {
                Ok(()) => outcome.migrated += 1,
                Err(_) if continue_after_error => outcome.errors += 1,
                Err(error) => return Err(error.to_string()),
            }
        }
        if outcome.errors > 0 || sessions.is_empty() {
            return Ok(outcome);
        }
        if read_regular(&source)?.as_ref() != Some(&contents) {
            return Err("The old configuration changed. Old files have been retained.".into());
        }
        for path in [
            source.with_file_name("awsesh-tokens"),
            source.with_file_name("awsesh-accounts"),
            source,
        ] {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("Could not remove {}: {error}", path.display())),
            }
        }
        Ok(outcome)
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    let mut preview = false;
    let mut force = false;
    for argument in args {
        match argument.as_str() {
            "--dry-run" => preview = true,
            "--force" => force = true,
            "-h" | "--help" => {
                println!("Usage: sesh migrate [--dry-run] [--force]");
                return Ok(());
            }
            _ => return Err(format!("Unexpected migration option {argument:?}")),
        }
    }

    let Some(plan) = Plan::load()? else {
        println!(
            "{}",
            sesh_command_service::paint("32", "No old config found. Nothing to migrate.")
        );
        return Ok(());
    };
    if !force && !plan.paths.workflow_snapshot(None)?.sessions.is_empty() {
        println!(
            "{} Use --force to migrate anyway.",
            sesh_command_service::paint("33", "You already have sessions in the new format.")
        );
        return Ok(());
    }
    let sessions = &plan.sessions;
    println!("Sessions to migrate: {}", sessions.len());
    for session in sessions {
        println!("  - {}", super::snapshot::display(&session.name));
    }
    if preview {
        println!(
            "{}",
            sesh_command_service::paint("32", "Dry run complete. No changes made.")
        );
        return Ok(());
    }
    if sessions.is_empty() {
        println!("No sessions to migrate. No changes made.");
        return Ok(());
    }
    println!(
        "{}",
        sesh_command_service::paint(
            "33",
            "Back up the old config, migrate sessions and remove the old profiles, tokens and accounts?"
        )
    );
    println!("Press Enter to continue, Ctrl+C to cancel.");
    io::stdout().flush().map_err(|error| error.to_string())?;
    let mut answer = String::new();
    if io::stdin()
        .read_line(&mut answer)
        .map_err(|error| error.to_string())?
        == 0
        || !answer.trim().is_empty()
    {
        return Err("Migration cancelled".into());
    }
    let outcome = plan.apply(false)?;
    println!(
        "{} Backup: {}",
        sesh_command_service::paint("32", "Migration complete."),
        super::snapshot::display(&outcome.backup.to_string_lossy())
    );
    Ok(())
}

fn read_regular(path: &Path) -> Result<Option<String>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => fs::read_to_string(path)
            .map(Some)
            .map_err(|error| format!("{}: {error}", path.display())),
        Ok(_) => Err(format!("Expected a regular file at {}", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn parse_sessions(contents: &str) -> Vec<Session> {
    let mut sections: Vec<(&str, BTreeMap<&str, &str>)> = Vec::new();
    let mut current = None;
    for line in contents.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|value| value.strip_suffix(']'))
        {
            let index = sections
                .iter()
                .position(|(existing, _)| *existing == name)
                .unwrap_or_else(|| {
                    sections.push((name, BTreeMap::new()));
                    sections.len() - 1
                });
            current = Some(index);
        } else if let Some(index) = current
            && let Some((key, value)) = line.split_once('=')
        {
            sections[index].1.insert(key.trim(), value.trim());
        }
    }
    sections
        .into_iter()
        .filter(|(name, _)| *name != "metadata")
        .map(|(name, fields)| {
            let field = |key, legacy| {
                fields
                    .get(key)
                    .filter(|value| !value.is_empty())
                    .or_else(|| fields.get(legacy))
                    .copied()
                    .unwrap_or_default()
                    .to_owned()
            };
            Session {
                name: name.into(),
                start_url: field("start_url", "startUrl"),
                sso_region: field("sso_region", "ssoRegion"),
                default_region: field("default_region", "defaultRegion"),
                is_china: None,
            }
        })
        .collect()
}
