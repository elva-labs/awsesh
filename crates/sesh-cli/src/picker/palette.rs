use opentui::prelude::{Color, Theme, ThemeMode};
use opentui::term::TerminalPalette;
use serde_json::Value;
use sesh_appearance::ThemeCatalog;
use std::path::Path;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Appearance {
    pub(super) theme: Theme,
    pub(super) secondary: Color,
    pub(super) info: Color,
}

pub(super) fn terminal_colors(
    config: &Value,
    config_dir: &Path,
    terminal: Option<&TerminalPalette>,
    detected: Option<ThemeMode>,
) -> Appearance {
    let catalog = ThemeCatalog::load(config_dir).unwrap_or_default();
    theme_colors(
        &catalog,
        config["theme"].as_str().unwrap_or("system"),
        config["theme_mode"].as_str().unwrap_or("system"),
        terminal,
        detected,
    )
}

pub(super) fn theme_colors(
    catalog: &ThemeCatalog,
    name: &str,
    mode: &str,
    terminal: Option<&TerminalPalette>,
    detected: Option<ThemeMode>,
) -> Appearance {
    let mode = match mode {
        "light" => ThemeMode::Light,
        "dark" => ThemeMode::Dark,
        _ => detected
            .or_else(|| terminal.and_then(TerminalPalette::mode))
            .unwrap_or(ThemeMode::Dark),
    };
    if name == "system"
        && let Some(palette) = terminal.filter(|p| p.colors.first().is_some_and(Option::is_some))
    {
        return Appearance {
            theme: system_theme(palette, mode),
            secondary: ansi_color(palette, 5),
            info: ansi_color(palette, 6),
        };
    }
    let variant = if mode == ThemeMode::Light {
        "light"
    } else {
        "dark"
    };
    catalog
        .palettes(name)
        .ok()
        .flatten()
        .or_else(|| catalog.palettes("opencode").ok().flatten())
        .and_then(|palettes| {
            let palette = &palettes[variant];
            Some(Appearance {
                theme: map_palette(palette)?,
                secondary: Color::parse(palette["secondary"].as_str()?)?,
                info: Color::parse(palette["info"].as_str()?)?,
            })
        })
        .unwrap_or_else(|| {
            let theme = Theme::for_mode(mode);
            Appearance {
                theme,
                secondary: Color::MAGENTA,
                info: theme.accent,
            }
        })
}

fn ansi_color(palette: &TerminalPalette, index: usize) -> Color {
    palette
        .colors
        .get(index)
        .copied()
        .flatten()
        .unwrap_or(Color::rgb(0, 0, 0))
}

fn system_theme(palette: &TerminalPalette, mode: ThemeMode) -> Theme {
    let entry = |index| ansi_color(palette, index);
    let background = palette.background.unwrap_or_else(|| entry(0));
    let foreground = palette
        .foreground
        .or_else(|| palette.colors.get(7).copied().flatten())
        .unwrap_or(Color::rgb(255, 255, 255));
    let luminance = 0.299 * f64::from(background.r)
        + 0.587 * f64::from(background.g)
        + 0.114 * f64::from(background.b);
    let dark = mode == ThemeMode::Dark;
    let gray = |value: f64| {
        let value = value.floor() as u8;
        Color::rgb(value, value, value)
    };
    let shade = |step: u8| {
        let fraction = f64::from(step) / 12.0 * 0.4;
        if dark && luminance < 10.0 {
            return gray(fraction * 255.0);
        }
        if !dark && luminance > 245.0 {
            return gray(255.0 - fraction * 255.0);
        }
        let scale = if dark {
            (luminance + (255.0 - luminance) * fraction) / luminance
        } else {
            1.0 - fraction
        };
        let channel = |value: u8| (f64::from(value) * scale).floor() as u8;
        Color::rgb(
            channel(background.r),
            channel(background.g),
            channel(background.b),
        )
    };
    let muted = gray(if dark {
        if luminance < 10.0 {
            180.0
        } else {
            (160.0 + luminance * 0.3).min(200.0)
        }
    } else if luminance > 245.0 {
        75.0
    } else {
        (100.0 - (255.0 - luminance) * 0.2).max(60.0)
    });
    Theme {
        background,
        foreground,
        muted,
        surface: shade(2),
        accent: entry(6),
        border: shade(7),
        focus: shade(8),
        selection_bg: entry(6),
        selection_fg: background,
        highlight_bg: entry(6),
        highlight_fg: background,
        input_bg: shade(3),
        input_focused_bg: shade(3),
        cursor: entry(6),
        track: shade(6),
        thumb: shade(7),
        success: entry(2),
        warning: entry(3),
        error: entry(1),
    }
}

fn map_palette(palette: &Value) -> Option<Theme> {
    let color = |token: &str| palette[token].as_str().and_then(Color::parse);
    let background = color("background")?;
    let foreground = color("text")?;
    let primary = color("primary")?;
    let border = color("border")?;
    let selection_fg = if palette["hasSelectedListItemText"].as_bool()? {
        color("selectedListItemText")?
    } else if background.a == 0 {
        match ThemeMode::from_background(primary) {
            ThemeMode::Light => Color::rgb(0, 0, 0),
            ThemeMode::Dark => Color::rgb(255, 255, 255),
        }
    } else {
        background
    };

    Some(Theme {
        background,
        surface: color("backgroundPanel")?,
        foreground,
        muted: color("textMuted")?,
        accent: color("accent")?,
        border,
        focus: color("borderActive")?,
        selection_bg: primary,
        selection_fg,
        highlight_bg: primary,
        highlight_fg: background,
        input_bg: color("backgroundElement")?,
        input_focused_bg: color("backgroundMenu")?,
        cursor: primary,
        track: color("borderSubtle")?,
        thumb: border,
        success: color("success")?,
        warning: color("warning")?,
        error: color("error")?,
    })
}
