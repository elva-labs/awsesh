use rune::Color;
use rune_kit::{Kit, PaletteSeed};
use serde::Deserialize;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

#[derive(Clone, Deserialize)]
#[serde(try_from = "String")]
pub struct TransportColor(Color);

impl TransportColor {
    fn hash_bits(&self, state: &mut impl Hasher) {
        self.0.r.to_bits().hash(state);
        self.0.g.to_bits().hash(state);
        self.0.b.to_bits().hash(state);
        self.0.a.to_bits().hash(state);
    }
}

impl TryFrom<String> for TransportColor {
    type Error = anyhow::Error;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let hex = value.strip_prefix('#').unwrap_or_default();
        anyhow::ensure!(
            matches!(hex.len(), 6 | 8) && hex.bytes().all(|digit| digit.is_ascii_hexdigit()),
            "Invalid normalized theme color"
        );
        rune::color::hex(&value)
            .map(Self)
            .ok_or_else(|| anyhow::anyhow!("Invalid theme color"))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Palette {
    primary: TransportColor,
    error: TransportColor,
    warning: TransportColor,
    info: TransportColor,
    text: TransportColor,
    text_muted: TransportColor,
    selected_list_item_text: TransportColor,
    background: TransportColor,
    background_panel: TransportColor,
    background_element: TransportColor,
    background_menu: TransportColor,
    border: TransportColor,
    border_active: TransportColor,
    border_subtle: TransportColor,
    has_selected_list_item_text: bool,
}

impl Palette {
    pub fn from_rgba_bytes(rgba: &[[u8; 4]; 14], has_selected_list_item_text: bool) -> Self {
        #[inline]
        fn c([r, g, b, a]: [u8; 4]) -> TransportColor {
            TransportColor(Color {
                r: rune::color::srgb_decode(f32::from(r) / 255.),
                g: rune::color::srgb_decode(f32::from(g) / 255.),
                b: rune::color::srgb_decode(f32::from(b) / 255.),
                a: f32::from(a) / 255.,
            })
        }
        Self {
            primary: c(rgba[0]),
            error: c(rgba[1]),
            warning: c(rgba[2]),
            info: c(rgba[3]),
            text: c(rgba[4]),
            text_muted: c(rgba[5]),
            selected_list_item_text: c(rgba[6]),
            background: c(rgba[7]),
            background_panel: c(rgba[8]),
            background_element: c(rgba[9]),
            background_menu: c(rgba[10]),
            border: c(rgba[11]),
            border_active: c(rgba[12]),
            border_subtle: c(rgba[13]),
            has_selected_list_item_text,
        }
    }

    fn hash_bits(&self, state: &mut impl Hasher) {
        self.primary.hash_bits(state);
        self.error.hash_bits(state);
        self.warning.hash_bits(state);
        self.info.hash_bits(state);
        self.text.hash_bits(state);
        self.text_muted.hash_bits(state);
        self.selected_list_item_text.hash_bits(state);
        self.background.hash_bits(state);
        self.background_panel.hash_bits(state);
        self.background_element.hash_bits(state);
        self.background_menu.hash_bits(state);
        self.border.hash_bits(state);
        self.border_active.hash_bits(state);
        self.border_subtle.hash_bits(state);
        self.has_selected_list_item_text.hash(state);
    }
}

#[derive(Deserialize)]
pub struct Palettes {
    light: Palette,
    dark: Palette,
}

impl Palettes {
    pub fn new(light: Palette, dark: Palette) -> Self {
        Self { light, dark }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Appearance {
    pub theme: String,
    pub mode: String,
    pub translucency: f32,
    pub sidebar_visible: bool,
    pub sidebar_width: f32,
    #[serde(default = "default_access_set_list_width")]
    pub access_set_list_width: f32,
    pub inspector_width: Option<f32>,
    #[serde(default)]
    pub shortcuts: std::collections::BTreeMap<String, String>,
    pub themes: Vec<String>,
    pub palettes: Option<Palettes>,
    pub warnings: Vec<String>,
}

fn default_access_set_list_width() -> f32 {
    286.
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            mode: "system".into(),
            translucency: 10.,
            sidebar_visible: true,
            sidebar_width: 216.,
            access_set_list_width: default_access_set_list_width(),
            inspector_width: None,
            shortcuts: Default::default(),
            themes: vec!["system".into()],
            palettes: None,
            warnings: vec![],
        }
    }
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub background: Color,
    pub panel: Color,
    pub element: Color,
    pub menu: Color,
    pub text: Color,
    pub muted: Color,
    pub border: Color,
    pub control_hover: Color,
    pub control_press: Color,
    pub accent: Color,
    pub selection: Color,
    pub selected_text: Color,
    pub warning: Color,
    pub warning_text: Color,
    pub danger: Color,
    pub danger_text: Color,
    pub info: Color,
}

pub struct CachedTheme {
    pub fingerprint: u64,
    pub dark: bool,
    pub colors: Colors,
    pub kit: Kit,
}

fn color(value: &str) -> Color {
    rune::color::hex(value).unwrap_or(Color::BLACK)
}

fn contrasting_text(background: Color) -> Color {
    let luminance = background.luminance();
    if (luminance + 0.05) / 0.05 > 1.05 / (luminance + 0.05) {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

pub(crate) fn readable_text(foreground: Color, background: Color) -> Color {
    let target = contrasting_text(background);
    let mut result = foreground;
    for _ in 0..20 {
        let a = composite(background, result).luminance();
        let b = background.luminance();
        if (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5 {
            break;
        }
        result = result.mix(target, 0.1);
    }
    result
}

fn composite(background: Color, foreground: Color) -> Color {
    let [r, g, b, a] = rune::color::over(foreground.premul_srgb(1.), background.premul_srgb(1.));
    if a == 0. {
        return Color::TRANSPARENT;
    }
    Color {
        r: rune::color::srgb_decode(r / a),
        g: rune::color::srgb_decode(g / a),
        b: rune::color::srgb_decode(b / a),
        a,
    }
}

impl Appearance {
    pub fn dark(&self, system_dark: bool) -> bool {
        match self.mode.as_str() {
            "light" => false,
            "dark" => true,
            _ => system_dark,
        }
    }

    pub fn theme_fingerprint(&self, system_dark: bool) -> u64 {
        let dark = self.dark(system_dark);
        let mut hasher = DefaultHasher::new();
        dark.hash(&mut hasher);
        self.theme.hash(&mut hasher);
        self.mode.hash(&mut hasher);
        match &self.palettes {
            Some(palettes) => {
                1u8.hash(&mut hasher);
                if dark {
                    palettes.dark.hash_bits(&mut hasher);
                } else {
                    palettes.light.hash_bits(&mut hasher);
                }
            }
            None => 0u8.hash(&mut hasher),
        }
        hasher.finish()
    }

    pub fn resolve_cached(&self, system_dark: bool) -> CachedTheme {
        let fingerprint = self.theme_fingerprint(system_dark);
        let dark = self.dark(system_dark);
        let colors = self.colors(system_dark);
        let kit = self.kit_with_colors(system_dark, colors);
        CachedTheme {
            fingerprint,
            dark,
            colors,
            kit,
        }
    }

    pub fn colors(&self, system_dark: bool) -> Colors {
        let dark = self.dark(system_dark);
        let (control_hover, control_press) = if dark {
            (Color::WHITE.alpha(0.16), Color::WHITE.alpha(0.10))
        } else {
            (Color::BLACK.alpha(0.055), Color::BLACK.alpha(0.08))
        };
        if let Some(palettes) = &self.palettes {
            let p = if dark {
                &palettes.dark
            } else {
                &palettes.light
            };
            let background = composite(
                color(if dark { "#2b2d31" } else { "#f7f7f8" }),
                p.background.0,
            );
            let accent = composite(background, p.primary.0);
            let warning = p.warning.0;
            let danger = p.error.0;
            return Colors {
                background,
                panel: composite(background, p.background_panel.0),
                element: composite(background, p.background_element.0),
                menu: composite(background, p.background_menu.0),
                text: p.text.0,
                muted: readable_text(p.text_muted.0, background),
                border: p.border_subtle.0.alpha(0.32),
                control_hover,
                control_press,
                accent,
                selection: composite(background, accent.alpha(0.16)),
                selected_text: if p.has_selected_list_item_text {
                    p.selected_list_item_text.0
                } else {
                    p.text.0
                },
                warning,
                warning_text: readable_text(warning, background),
                danger,
                danger_text: readable_text(danger, background),
                info: p.info.0,
            };
        }
        let background = color(if dark { "#2b2d31" } else { "#f7f7f8" });
        let warning = color("#e9b653");
        let danger = color("#ef7474");
        Colors {
            background,
            panel: color(if dark { "#292b2f" } else { "#ededf0" }),
            element: color(if dark { "#1e2024" } else { "#ffffff" }),
            menu: color(if dark { "#25272b" } else { "#ffffff" }),
            text: color(if dark { "#e6e7eb" } else { "#202127" }),
            muted: color(if dark { "#a2a6b0" } else { "#656974" }),
            border: color(if dark { "#626671" } else { "#a0a3ad" }).alpha(0.25),
            control_hover,
            control_press,
            accent: color("#80b4ff"),
            selection: color(if dark { "#2b4162" } else { "#dce9ff" }),
            selected_text: color(if dark { "#e6e7eb" } else { "#172d50" }),
            warning,
            warning_text: readable_text(warning, background),
            danger,
            danger_text: readable_text(danger, background),
            info: color("#80b4ff"),
        }
    }

    pub fn kit_with_colors(&self, system_dark: bool, c: Colors) -> Kit {
        let mut kit = Kit::from_palette(PaletteSeed {
            bg: c.element,
            fg: c.text,
            accent: c.accent,
        });
        kit.c.bg_base = c.element;
        kit.c.page = c.background;
        kit.c.layer_01 = c.panel;
        kit.c.layer_02 = c.menu;
        kit.c.layer_03 = c.menu;
        kit.c.layer_04 = c.menu;
        kit.c.surface_raised = c.menu;
        kit.c.surface_float = c.menu;
        kit.c.text_base = c.text;
        kit.c.text_muted = c.muted;
        kit.c.text_faint = c.muted;
        kit.c.text_inverse = contrasting_text(c.accent);
        kit.c.icon_base = c.muted;
        kit.c.icon_muted = c.muted;
        kit.c.text_strong = c.text;
        kit.c.text_weak = c.muted;
        kit.c.border_base = c.border;
        if let Some(palettes) = &self.palettes {
            kit.c.border_base = if self.dark(system_dark) {
                palettes.dark.border.0
            } else {
                palettes.light.border.0
            }
            .alpha(0.4);
        }
        kit.c.border_focus = self
            .palettes
            .as_ref()
            .map(|p| {
                if self.dark(system_dark) {
                    p.dark.border_active.0
                } else {
                    p.light.border_active.0
                }
            })
            .unwrap_or(c.accent);
        kit.c.danger.fg = c.danger;
        kit.radius.md = 7.;
        kit
    }
}

#[cfg(test)]
#[test]
fn validates_color_transport_and_readable_text() -> anyhow::Result<()> {
    assert!(TransportColor::try_from("#ééé".to_owned()).is_err());
    assert!(TransportColor::try_from("#00000g".to_owned()).is_err());
    let color = TransportColor::try_from("#ff000080".to_owned())?;
    assert!((color.0.a - 128. / 255.).abs() < 0.0001);
    assert_eq!(contrasting_text(Color::BLACK), Color::WHITE);
    assert_eq!(contrasting_text(Color::WHITE), Color::BLACK);
    assert_eq!(
        contrasting_text(super::theme::color("#808080")),
        Color::BLACK
    );
    Ok(())
}
