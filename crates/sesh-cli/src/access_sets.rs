use crate::{Context, shell::Script, snapshot::display, write_json};
use anyhow::{Context as _, Result, bail, ensure};
use clap::Subcommand;
use sesh_profile_access::ProfileAccess;
use sesh_profiles::{EnvironmentOptions, ProfileBinding, ProfileGroups, ProfileSets};
use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Subcommand)]
pub enum AccessSet {
    /// List saved access sets.
    List {
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Save or replace an access set.
    #[command(visible_alias = "replace")]
    Define {
        /// Name of the access set.
        name: String,
        /// Define a profile binding. Repeat for each profile.
        #[arg(long, required = true, num_args = 4, value_names = ["ALIAS", "SESSION", "ACCOUNT_ID", "ROLE"])]
        profile: Vec<String>,
    },
    /// Remove a saved access set.
    Remove {
        /// Name of the access set.
        name: String,
    },
    /// Assume a saved set, optionally running a command after --.
    Exec {
        /// Name of the access set.
        name: String,
        /// Command and arguments to run with the selected access set.
        #[arg(last = true)]
        command: Vec<OsString>,
    },
    #[command(hide = true)]
    CredentialProcess { binding: String },
}

pub async fn run(context: &Context, command: AccessSet, eval: bool) -> Result<i32> {
    let groups = ProfileGroups::new(context.paths.config_dir.join("profile-groups"));
    match command {
        AccessSet::List { json } => {
            let sets = groups.list()?;
            if json {
                write_json(&mut io::stdout().lock(), &sets)?;
            } else if sets.is_empty() {
                println!("No access sets defined.");
            } else {
                for set in sets {
                    println!("{}", display(&set.name));
                    for profile in set.profiles {
                        println!(
                            "  {}: {} / {} / {}",
                            display(&profile.alias),
                            serde_json::to_string(&profile.session_name)?,
                            display(&profile.account_id),
                            display(&profile.role_name),
                        );
                    }
                }
            }
        }
        AccessSet::Define { name, profile } => {
            let profiles = profile
                .chunks_exact(4)
                .map(|fields| ProfileBinding {
                    alias: fields[0].clone(),
                    session_name: fields[1].clone(),
                    account_id: fields[2].clone(),
                    role_name: fields[3].clone(),
                })
                .collect::<Vec<_>>();
            let sets = profile_sets(context);
            groups
                .save(&name, &profiles, |profiles| sets.resolve(profiles))
                .await?;
        }
        AccessSet::Remove { name } => groups.remove(&name).await?,
        AccessSet::CredentialProcess { binding } => {
            let credentials = profile_sets(context).credential_process(&binding).await?;
            let mut output = io::stdout().lock();
            serde_json::to_writer(&mut output, &credentials)?;
            writeln!(output)?;
        }
        AccessSet::Exec { name, command } => {
            ensure!(
                !eval || command.is_empty(),
                "Use either --eval or -- <command>, not both"
            );
            if eval {
                let Some(set) = groups.get(&name)? else {
                    bail!("Access set not found: {name}");
                };
                println!("{}", scoped_environment(context, &set.profiles).await?);
            } else {
                context.workflow().assume_access_set(&name).await?;
                if let Some((program, args)) = command.split_first() {
                    return crate::shell::execute(program, args)
                        .with_context(|| format!("could not run {program:?}"));
                }
            }
        }
    }
    Ok(0)
}

fn profile_sets(context: &Context) -> ProfileSets<ProfileAccess> {
    ProfileSets::new(ProfileAccess::new(context.storage.clone()))
}

async fn scoped_environment(context: &Context, profiles: &[ProfileBinding]) -> Result<String> {
    let executable = env::current_exe()?;
    let executable = executable
        .to_str()
        .context("executable path is not valid Unicode")?;
    let prefix = [executable, "access-sets", "credential-process"];
    let script = profile_sets(context)
        .with_environment(
            profiles,
            EnvironmentOptions::new(&prefix),
            |environment| async move {
                let variables = environment.variables();
                let config_path = variables
                    .get(std::ffi::OsStr::new("AWS_CONFIG_FILE"))
                    .ok_or_else(|| io::Error::other("missing scoped AWS configuration"))?;
                let config = fs::read(config_path)?;
                let directory = cache_directory()?;
                let config_file = cache_config(&directory, &config)?;
                let credentials_file = directory.join("credentials");
                write_private(&credentials_file, b"")?;

                let mut script = Script::new();
                for (name, _) in env::vars_os() {
                    if !variables.contains_key(&name) {
                        if let Some(name) = name.to_str().filter(|name| shell_variable(name)) {
                            script.unset(name);
                        }
                    }
                }
                for (name, value) in [
                    ("AWS_CONFIG_FILE", config_file.as_os_str()),
                    ("AWS_SHARED_CREDENTIALS_FILE", credentials_file.as_os_str()),
                    ("AWS_SDK_LOAD_CONFIG", "1".as_ref()),
                    ("AWS_EC2_METADATA_DISABLED", "true".as_ref()),
                    ("BOTO_CONFIG", credentials_file.as_os_str()),
                ] {
                    let value = value.to_str().ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "cache path is not valid Unicode",
                        )
                    })?;
                    script.export(name, value);
                }
                Ok(script.finish())
            },
        )
        .await?;
    Ok(script)
}

fn shell_variable(value: &str) -> bool {
    let mut bytes = value.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn cache_directory() -> io::Result<PathBuf> {
    let base = env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|home| home.join(".cache")))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "cannot resolve cache directory"))?;
    let directory = base.join("awsesh/access-sets");
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&directory)?;
    Ok(directory)
}

fn cache_config(directory: &Path, config: &[u8]) -> io::Result<PathBuf> {
    let day = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs()
        / 86_400;
    for file in fs::read_dir(directory)? {
        let file = file?;
        if !file
            .file_name()
            .to_str()
            .is_some_and(|name| expired_cache_file(name, day))
        {
            continue;
        }
        let is_file = match file.file_type() {
            Ok(file_type) => file_type.is_file(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        };
        if is_file {
            match fs::remove_file(file.path()) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                result => result?,
            }
        }
    }
    let path = directory.join(format!("{day}-{:x}.config", Sha256::digest(config)));
    write_private(&path, config)?;
    Ok(path)
}

fn expired_cache_file(name: &str, day: u64) -> bool {
    let Some((file_day, identifier)) = name.split_once('-') else {
        return false;
    };
    if !file_day
        .parse::<u64>()
        .is_ok_and(|file_day| file_day < day.saturating_sub(30))
    {
        return false;
    }
    let hex = |byte: u8| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f');
    identifier
        .strip_suffix(".config")
        .is_some_and(|digest| digest.len() == 64 && digest.bytes().all(hex))
        || identifier
            .strip_suffix(".pending")
            .is_some_and(|id| id.len() == 36 && id.bytes().all(|byte| hex(byte) || byte == b'-'))
}

fn write_private(path: &Path, contents: &[u8]) -> io::Result<()> {
    let directory = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(contents)?;
    file.persist(path)?;
    Ok(())
}
