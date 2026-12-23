use std::{fs, io, path::Path};

use anyhow::{Context, Result, bail, ensure};
use icu_collator::Collator;
use num_traits::ToPrimitive;
use serde_json::{Map, Value, json};

use crate::read_json;

macro_rules! theme_source {
    ($name:literal) => {
        include_bytes!(concat!("../../../packages/themes/themes/", $name, ".json"))
    };
}

macro_rules! bundled_themes {
    ($($name:literal),+ $(,)?) => {
        &[$(($name, theme_source!($name))),+]
    };
}

pub(super) const GITHUB: &[u8] = theme_source!("github");
const BUNDLED: &[(&str, &[u8])] = bundled_themes![
    "aura",
    "ayu",
    "carbonfox",
    "catppuccin",
    "catppuccin-frappe",
    "catppuccin-macchiato",
    "cobalt2",
    "cursor",
    "deltarune",
    "dracula",
    "everforest",
    "flexoki",
    "github",
    "gruvbox",
    "kanagawa",
    "lucent-orng",
    "material",
    "matrix",
    "mercury",
    "monokai",
    "nightowl",
    "nord",
    "one-dark",
    "opencode",
    "orng",
    "osaka-jade",
    "palenight",
    "rosepine",
    "solarized",
    "synthwave84",
    "tokyonight",
    "undertale",
    "vercel",
    "vesper",
    "zenburn",
];

/// Read-only access to the bundled themes and validated custom overrides.
#[derive(Default)]
pub struct ThemeCatalog {
    custom: Map<String, Value>,
    pub(super) warnings: Vec<String>,
}

impl ThemeCatalog {
    /// Load custom JSON themes from `config_dir/themes`.
    pub fn load(config_dir: &Path) -> Result<Self> {
        let directory = config_dir.join("themes");
        let mut catalog = Self::default();
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(catalog),
            Err(error) => {
                return Err(error).with_context(|| format!("Reading {}", directory.display()));
            }
        };
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry.with_context(|| format!("Reading {}", directory.display()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".json") {
                files.push((name, entry.path()));
            }
        }
        files.sort_by(|(first, _), (second, _)| first.encode_utf16().cmp(second.encode_utf16()));
        for (filename, path) in files {
            let name = filename
                .strip_suffix(".json")
                .filter(|name| !name.is_empty())
                .unwrap_or(&filename);
            match custom_palettes(name, &path) {
                Ok(palettes) => {
                    catalog.custom.insert(name.to_owned(), palettes);
                }
                Err(error) => catalog.warnings.push(format!("{filename}: {error}")),
            }
        }
        Ok(catalog)
    }

    /// List available themes, with `system` first.
    pub fn names(&self) -> Result<Vec<&str>> {
        if self.custom.is_empty() {
            let mut names = Vec::with_capacity(BUNDLED.len() + 1);
            names.push("system");
            names.extend(BUNDLED.iter().map(|(name, _)| *name));
            return Ok(names);
        }
        let mut names: Vec<_> = BUNDLED.iter().map(|(name, _)| *name).collect();
        names.extend(
            self.custom
                .keys()
                .map(String::as_str)
                .filter(|name| !BUNDLED.iter().any(|(bundled, _)| name == bundled)),
        );
        let collator = Collator::try_new(Default::default(), Default::default())?;
        names.sort_by(|first, second| collator.compare(first, second));
        names.insert(0, "system");
        Ok(names)
    }

    /// Return the resolved light and dark palettes for a named theme.
    ///
    /// `system` and unknown names have no shared palette.
    pub fn palettes(&self, name: &str) -> Result<Option<Value>> {
        if let Some(palettes) = self.custom.get(name) {
            return Ok(Some(palettes.clone()));
        }
        BUNDLED
            .iter()
            .find(|(bundled, _)| *bundled == name)
            .map(|(_, source)| {
                if let Some(resolved_json) = sesh_blood::resolve_theme_json(source) {
                    return Ok(serde_json::from_str(&resolved_json)?);
                }
                let definition = serde_json::from_slice(source)?;
                resolve_palettes(&definition)
            })
            .transpose()
    }
}

fn custom_palettes(name: &str, path: &Path) -> Result<Value> {
    ensure!(
        name != "system",
        "The system theme is reserved for the interface's native appearance"
    );
    ensure!(!path.is_dir(), "Directories cannot be read like files");
    let raw = fs::read(path)?;
    if let Some(resolved_json) = sesh_blood::resolve_theme_json(&raw) {
        return Ok(serde_json::from_str(&resolved_json)?);
    }
    let definition = read_json(path)?;
    resolve_palettes(&definition)
}

fn resolve_palettes(definition: &Value) -> Result<Value> {
    let tokens = definition["theme"]
        .as_object()
        .context("A theme must contain a theme object")?;
    let definitions = definition
        .get("defs")
        .map(|defs| {
            defs.as_object()
                .context("Theme definitions must be an object")
        })
        .transpose()?;
    let light = resolve_theme(tokens, definitions, "light")?;
    let dark = resolve_theme(tokens, definitions, "dark")?;
    Ok(json!({ "light": light, "dark": dark }))
}

const COLOR_TOKENS: &[&str] = &[
    "primary",
    "secondary",
    "accent",
    "error",
    "warning",
    "success",
    "info",
    "text",
    "textMuted",
    "selectedListItemText",
    "background",
    "backgroundPanel",
    "backgroundElement",
    "backgroundMenu",
    "border",
    "borderActive",
    "borderSubtle",
    "diffAdded",
    "diffRemoved",
    "diffContext",
    "diffHunkHeader",
    "diffHighlightAdded",
    "diffHighlightRemoved",
    "diffAddedBg",
    "diffRemovedBg",
    "diffContextBg",
    "diffLineNumber",
    "diffAddedLineNumberBg",
    "diffRemovedLineNumberBg",
    "markdownText",
    "markdownHeading",
    "markdownLink",
    "markdownLinkText",
    "markdownCode",
    "markdownBlockQuote",
    "markdownEmph",
    "markdownStrong",
    "markdownHorizontalRule",
    "markdownListItem",
    "markdownListEnumeration",
    "markdownImage",
    "markdownImageText",
    "markdownCodeBlock",
    "syntaxComment",
    "syntaxKeyword",
    "syntaxFunction",
    "syntaxVariable",
    "syntaxString",
    "syntaxNumber",
    "syntaxType",
    "syntaxOperator",
    "syntaxPunctuation",
];

fn resolve_theme(
    tokens: &Map<String, Value>,
    definitions: Option<&Map<String, Value>>,
    mode: &str,
) -> Result<Value> {
    let mut colors = Map::new();
    for &token in COLOR_TOKENS {
        let fallback = match token {
            "selectedListItemText" => "background",
            "backgroundMenu" => "backgroundElement",
            _ => token,
        };
        let value = tokens.get(token).or_else(|| tokens.get(fallback));
        let color = resolve_color(value, tokens, definitions, mode)?;
        colors.insert(token.into(), Value::String(color));
    }

    let opacity = tokens
        .get("subtleOpacity")
        .cloned()
        .unwrap_or_else(|| json!(0.6));
    ensure!(
        opacity
            .as_f64()
            .is_some_and(|number| (0.0..=1.0).contains(&number)),
        "Theme subtleOpacity must be between 0 and 1"
    );
    colors.insert(
        "hasSelectedListItemText".into(),
        json!(tokens.contains_key("selectedListItemText")),
    );
    colors.insert("subtleOpacity".into(), opacity);
    Ok(Value::Object(colors))
}

fn resolve_color<'theme>(
    mut value: Option<&'theme Value>,
    tokens: &'theme Map<String, Value>,
    definitions: Option<&'theme Map<String, Value>>,
    mode: &str,
) -> Result<String> {
    let mut references = Vec::new();
    loop {
        match value {
            Some(Value::Number(number)) => {
                let code = number
                    .as_f64()
                    .filter(|number| number.fract() == 0.0)
                    .and_then(|number| number.to_u8())
                    .context("ANSI colors must be integers from 0 to 255")?;
                return Ok(ansi_color(code));
            }
            Some(Value::Object(variants)) => value = variants.get(mode),
            Some(Value::String(color)) => {
                if matches!(color.as_str(), "transparent" | "none") {
                    return Ok("#00000000".into());
                }
                if let Some(hex) = color.strip_prefix('#')
                    && matches!(hex.len(), 3 | 4 | 6 | 8)
                    && hex.bytes().all(|digit| digit.is_ascii_hexdigit())
                {
                    if hex.len() <= 4 {
                        let mut expanded = String::from("#");
                        for digit in hex.chars() {
                            expanded.push(digit);
                            expanded.push(digit);
                        }
                        return Ok(expanded);
                    }
                    return Ok(color.clone());
                }
                if references.contains(&color.as_str()) {
                    references.push(color);
                    bail!("Circular theme reference: {}", references.join(" → "));
                }
                ensure!(
                    references.len() < 128,
                    "Theme references are too deeply nested"
                );
                value = Some(
                    definitions
                        .and_then(|definitions| definitions.get(color))
                        .or_else(|| tokens.get(color))
                        .with_context(|| {
                            format!("Color reference \"{color}\" not found in defs or theme")
                        })?,
                );
                references.push(color);
            }
            _ => bail!("Theme colors must be hex, ANSI, references or light/dark variants"),
        }
    }
}

fn ansi_color(code: u8) -> String {
    const BASIC: [&str; 16] = [
        "#000000", "#800000", "#008000", "#808000", "#000080", "#800080", "#008080", "#c0c0c0",
        "#808080", "#ff0000", "#00ff00", "#ffff00", "#0000ff", "#ff00ff", "#00ffff", "#ffffff",
    ];
    match code {
        0..=15 => BASIC[usize::from(code)].into(),
        16..=231 => {
            let index = code - 16;
            let [red, green, blue] = [index / 36, index / 6 % 6, index % 6]
                .map(|value| if value == 0 { 0 } else { value * 40 + 55 });
            format!("#{red:02x}{green:02x}{blue:02x}")
        }
        232..=255 => {
            let gray = (code - 232) * 10 + 8;
            format!("#{gray:02x}{gray:02x}{gray:02x}")
        }
    }
}
