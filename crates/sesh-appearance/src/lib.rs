mod catalog;

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use tempfile::NamedTempFile;

pub use catalog::ThemeCatalog;

const PREFERENCE_FIELDS: [&str; 9] = [
    "theme",
    "mode",
    "translucency",
    "sidebarVisible",
    "sidebarWidth",
    "accessSetListWidth",
    "inspectorWidth",
    "compactAccounts",
    "shortcuts",
];

/// Read desktop appearance, optionally applying and persisting a partial selection.
pub fn configure(config_dir: &Path, data_dir: &Path, selection: Option<&Value>) -> Result<Value> {
    let mut catalog = ThemeCatalog::load(config_dir)?;
    let filename = config_dir.join("desktop.json");
    let mut requested = preferences(stored_preferences(&filename, data_dir)?)?;
    let mut explicit_theme = false;
    if let Some(selection) = selection {
        let selection = selection
            .as_object()
            .context("Invalid appearance preferences")?;
        explicit_theme = selection.contains_key("theme");
        for field in PREFERENCE_FIELDS {
            if let Some(value) = selection.get(field) {
                requested[field] = value.clone();
            }
        }
        requested = preferences(requested)?;
    }

    let theme = requested["theme"]
        .as_str()
        .context("Theme must be a name")?;
    let mut selected = requested.clone();
    let palettes = if theme == "system" {
        None
    } else {
        catalog.palettes(theme)?
    };
    if theme != "system" && palettes.is_none() {
        ensure!(!explicit_theme, "Theme not found: {theme}");
        catalog.warnings.push(format!(
            "Theme \"{theme}\" is unavailable; using the system theme"
        ));
        selected["theme"] = json!("system");
    }
    selected["themes"] = json!(catalog.names()?);
    if let Some(palettes) = palettes {
        selected["palettes"] = palettes;
    }
    selected["warnings"] = json!(catalog.warnings);

    if selection.is_some() {
        fs::create_dir_all(config_dir)
            .with_context(|| format!("Creating {}", config_dir.display()))?;
        let bytes = serde_json::to_vec_pretty(&requested)?;
        stage(config_dir, &bytes)?
            .persist(&filename)
            .map_err(|failure| failure.error)
            .with_context(|| format!("Writing {}", filename.display()))?;
    }
    Ok(selected)
}

/// Create the custom theme directory and install the example if it does not exist.
pub fn prepare_theme_directory(config_dir: &Path) -> Result<PathBuf> {
    let directory = config_dir.join("themes");
    fs::create_dir_all(&directory).with_context(|| format!("Creating {}", directory.display()))?;
    let example = directory.join("theme.json.example");
    match fs::symlink_metadata(&example) {
        Ok(_) => return Ok(directory),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| format!("Inspecting {}", example.display()));
        }
    }
    match stage(&directory, catalog::GITHUB)?
        .persist_noclobber(&example)
        .map_err(|failure| failure.error)
    {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error).with_context(|| format!("Writing {}", example.display())),
    }
    Ok(directory)
}

fn stage(directory: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(directory)
        .with_context(|| format!("Creating temporary file in {}", directory.display()))?;
    file.write_all(bytes)
        .with_context(|| format!("Writing {}", file.path().display()))?;
    Ok(file)
}

fn stored_preferences(filename: &Path, data_dir: &Path) -> Result<Value> {
    if let Some(value) = read_optional_json(filename)? {
        return Ok(value);
    }
    let legacy = data_dir.join("storage/preference/desktop-appearance.json");
    let previous = read_optional_json(&legacy)?;
    let mode = previous
        .as_ref()
        .and_then(|value| value["appearance"].as_str())
        .filter(|mode| matches!(*mode, "light" | "dark"))
        .unwrap_or("system");
    Ok(json!({ "theme": "system", "mode": mode }))
}

fn read_optional_json(path: &Path) -> Result<Option<Value>> {
    match fs::metadata(path) {
        Ok(metadata) if !metadata.is_file() => Ok(None),
        Ok(_) => read_json(path)
            .map(Some)
            .with_context(|| format!("Reading {}", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Reading {}", path.display())),
    }
}

fn read_json(path: &Path) -> Result<Value> {
    let bytes = fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(serde_json::from_str(
        text.strip_prefix('\u{feff}').unwrap_or(&text),
    )?)
}

fn preferences(mut value: Value) -> Result<Value> {
    let fields = value
        .as_object_mut()
        .filter(|fields| fields.contains_key("theme") && fields.contains_key("mode"))
        .context("Appearance preferences must contain theme and mode")?;
    ensure!(fields["theme"].is_string(), "Theme must be a name");
    ensure!(
        matches!(fields["mode"].as_str(), Some("system" | "light" | "dark")),
        "Appearance must be system, light or dark"
    );

    let legacy = fields.remove("translucent");
    let opaque = legacy == Some(json!(false));
    for (field, default) in [
        ("translucency", json!(if opaque { 0 } else { 10 })),
        ("sidebarVisible", json!(true)),
        ("sidebarWidth", json!(216)),
        ("accessSetListWidth", json!(286)),
        ("inspectorWidth", Value::Null),
        ("compactAccounts", json!(false)),
        ("shortcuts", json!({})),
    ] {
        fields.entry(field).or_insert(default);
    }

    let shortcuts = fields["shortcuts"]
        .as_object()
        .context("Shortcuts must be an object")?;
    for (action, shortcut) in shortcuts {
        let Some(shortcut) = shortcut.as_str() else {
            bail!("Invalid shortcut preference");
        };
        ensure!(
            action.len() <= 64
                && action
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_lowercase)
                && action
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
                && shortcut.encode_utf16().count() <= 64
                && !shortcut.chars().any(javascript_whitespace),
            "Invalid shortcut preference"
        );
    }
    ensure!(
        legacy.is_none_or(|value| value.is_boolean()),
        "Translucent mode must be a boolean"
    );
    ensure!(
        fields["sidebarVisible"].is_boolean(),
        "Sidebar visibility must be a boolean"
    );
    ensure!(
        fields["compactAccounts"].is_boolean(),
        "Compact accounts must be a boolean"
    );
    for (field, minimum, maximum, label) in [
        ("sidebarWidth", 192, 400, "Sidebar width"),
        ("accessSetListWidth", 208, 380, "Access set list width"),
        ("inspectorWidth", 272, 560, "Inspector width"),
        ("translucency", 0, 100, "Translucency"),
    ] {
        let value = &fields[field];
        if field == "inspectorWidth" && value.is_null() {
            continue;
        }
        ensure!(
            value
                .as_f64()
                .is_some_and(|number| (f64::from(minimum)..=f64::from(maximum)).contains(&number)),
            "{label} must be between {minimum} and {maximum}"
        );
    }
    if opaque {
        fields.insert("translucency".into(), json!(0));
    }
    Ok(Value::Object(
        PREFERENCE_FIELDS
            .into_iter()
            .map(|field| (field.to_owned(), fields.remove(field).unwrap_or_default()))
            .collect(),
    ))
}

fn javascript_whitespace(character: char) -> bool {
    // ECMAScript includes the BOM and excludes the Unicode next-line character.
    (character.is_whitespace() && character != '\u{0085}') || character == '\u{feff}'
}
