use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sesh_appearance::ThemeCatalog;
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};

pub(super) fn path() -> Result<PathBuf> {
    let paths = sesh_core::SnapshotPaths::from_environment().map_err(anyhow::Error::msg)?;
    Ok(paths.config_dir.join("config.json"))
}

fn read(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("Could not read config.json"),
    }
}

fn parse(text: Option<&str>) -> Result<Value> {
    let config = match text {
        Some(text) => serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .context("Invalid config.json; open it in the external editor to fix it")?,
        None => json!({}),
    };
    ensure!(config.is_object(), "config.json must contain a JSON object");
    Ok(config)
}

pub(super) fn load() -> Result<Value> {
    parse(read(&path()?)?.as_deref())
}

pub(super) struct DialogSettings<'a> {
    pub(super) mode: &'a str,
    pub(super) date: &'a str,
    pub(super) time: &'a str,
    pub(super) mouse_edge_scroll: bool,
    pub(super) wsl: bool,
}

impl<'a> DialogSettings<'a> {
    pub(super) fn from_config(config: &'a Value) -> Self {
        Self {
            mode: config["theme_mode"].as_str().unwrap_or("system"),
            date: config["dateFormat"].as_str().unwrap_or("dd/mm/yyyy"),
            time: config["timeFormat"].as_str().unwrap_or("24h"),
            mouse_edge_scroll: config["mouseEdgeScroll"].as_bool().unwrap_or(false),
            wsl: config["useWslCredentials"].as_bool().unwrap_or(false),
        }
    }
}

pub(super) fn theme_catalog() -> Result<ThemeCatalog> {
    let path = path()?;
    let directory = path.parent().context("Missing configuration directory")?;
    ThemeCatalog::load(directory)
}

pub(super) fn save(field: &'static str, value: Value) -> Result<()> {
    update(|config| config[field] = value)
}

pub(super) fn save_keybind(action: &str, bindings: &[String], defaults: &[&str]) -> Result<()> {
    update(|config| {
        if bindings == defaults {
            if let Some(overrides) = config["keybinds"].as_object_mut() {
                overrides.remove(action);
                if overrides.is_empty() {
                    config
                        .as_object_mut()
                        .map(|object| object.remove("keybinds"));
                }
            }
        } else {
            if !config["keybinds"].is_object() {
                config["keybinds"] = json!({});
            }
            config["keybinds"][action] = json!(bindings);
        }
    })
}

fn update(change: impl FnOnce(&mut Value)) -> Result<()> {
    let path = path()?;
    let directory = path.parent().context("Missing configuration directory")?;
    fs::create_dir_all(directory)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("config.json.lock"))?;
    lock.lock()?;

    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file(),
                "config.json is not a regular file; use the external editor"
            );
            Some(metadata)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let original = read(&path)?;
    let mut config = parse(original.as_deref())?;
    change(&mut config);
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    if let Some(metadata) = metadata {
        temporary
            .as_file()
            .set_permissions(metadata.permissions())?;
    }
    serde_json::to_writer_pretty(temporary.as_file_mut(), &config)?;
    writeln!(temporary)?;
    temporary.as_file().sync_all()?;
    ensure!(
        read(&path)? == original,
        "config.json changed while saving; retry the edit"
    );
    if original.is_some() {
        temporary.persist(&path).map_err(|error| error.error)?;
    } else {
        temporary
            .persist_noclobber(&path)
            .map_err(|error| error.error)?;
    }
    Ok(())
}

pub(super) fn edit() -> Result<()> {
    let path = path()?;
    let directory = path.parent().context("Missing configuration directory")?;
    fs::create_dir_all(directory)?;
    if !path.exists() {
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        writeln!(temporary, "{{}}")?;
        if let Err(error) = temporary.persist_noclobber(&path)
            && error.error.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(error.error.into());
        }
    }
    let editor = ["VISUAL", "EDITOR"]
        .iter()
        .find_map(|name| env::var_os(name).filter(|value| !value.is_empty()));
    let mut command = if let Some(editor) = editor {
        Command::new(editor)
    } else if cfg!(target_os = "windows") {
        Command::new("notepad")
    } else {
        let mut command = Command::new(crate::shell::opener());
        if cfg!(target_os = "macos") {
            command.arg("-Wt");
        }
        command
    };
    let status = command
        .arg(path)
        .status()
        .context("Could not open the config editor")?;
    ensure!(
        status.success(),
        "The configuration editor exited unsuccessfully"
    );
    Ok(())
}

pub(super) fn valid_region(value: &str) -> bool {
    let parts: Vec<_> = value.split('-').collect();
    let [country, subdivisions @ .., number] = parts.as_slice() else {
        return false;
    };
    country.len() == 2
        && country.bytes().all(|byte| byte.is_ascii_lowercase())
        && !subdivisions.is_empty()
        && subdivisions
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_lowercase()))
        && !number.is_empty()
        && number.bytes().all(|byte| byte.is_ascii_digit())
}
