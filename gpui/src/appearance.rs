use std::{borrow::Cow, cell::RefCell, collections::BTreeMap, path::PathBuf, sync::OnceLock};

use ely_gpui_component::{
    Assets,
    theme::{Mode, Theme},
};
use gpui::{App, AssetSource, SharedString};

use crate::ui::*;

pub const CHANNEL_ICONS: [&str; 15] = [
    "game",
    "chat",
    "music",
    "system",
    "mic",
    "broadcast",
    "browser",
    "terminal",
    "star",
    "generic",
    "headphones",
    "public",
    "webcam",
    "camera",
    "forum",
];

pub fn channel_icon_id(name: &str) -> &str {
    match name {
        "sports_esports" => "game",
        "music_note" => "music",
        "desktop_windows" => "system",
        "globe" => "public",
        other if CHANNEL_ICONS.contains(&other) => other,
        _ => "generic",
    }
}

pub struct WaveSinkAssets;

impl AssetSource for WaveSinkAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if let Some(name) = path
            .strip_prefix("wavesink/channel/")
            .and_then(|name| name.strip_suffix(".svg"))
        {
            static PATHS: OnceLock<BTreeMap<&'static str, &'static str>> = OnceLock::new();
            let paths = PATHS.get_or_init(|| {
                serde_json::from_str(include_str!("../../assets/channel-icons.json"))
                    .expect("bundled channel icons")
            });
            let drawing = paths.get(name);
            return Ok(drawing.map(|drawing| Cow::Owned(format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="none" stroke="white" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" d="{drawing}"/></svg>"#
            ).into_bytes())));
        }
        Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Assets.list(path)
    }
}

#[derive(Clone)]
pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub description: String,
    mode: Mode,
    colors: BTreeMap<&'static str, u32>,
}

pub fn presets() -> &'static [Preset] {
    static PRESETS: OnceLock<Vec<Preset>> = OnceLock::new();
    PRESETS.get_or_init(|| {
        #[derive(serde::Deserialize)]
        struct BundledPreset<'a> {
            id: &'a str,
            label: &'a str,
            description: &'a str,
            mode: &'a str,
            #[serde(borrow)]
            colors: BTreeMap<&'a str, &'a str>,
        }
        let bundled: Vec<BundledPreset<'static>> =
            serde_json::from_str(include_str!("../../assets/bundled-themes.json"))
                .expect("bundled Omarchy palettes");
        let original = Preset {
            id: "original",
            label: "Original",
            description: "WaveSink’s dark graphite palette with indigo accents.".into(),
            mode: Mode::Dark,
            colors: BTreeMap::new(),
        };
        std::iter::once(original)
            .chain(bundled.into_iter().map(|theme| {
                Preset {
                    id: theme.id,
                    label: theme.label,
                    description: theme.description.into(),
                    mode: if theme.mode == "light" {
                        Mode::Light
                    } else {
                        Mode::Dark
                    },
                    colors: theme
                        .colors
                        .into_iter()
                        .map(|(key, hex)| {
                            (
                                key,
                                u32::from_str_radix(hex.trim_start_matches('#'), 16)
                                    .expect("bundled palette color"),
                            )
                        })
                        .collect(),
                }
            }))
            .collect()
    })
}

thread_local! {
    static PALETTE: RefCell<BTreeMap<u32, u32>> = RefCell::default();
}

pub fn substitute(hex: u32) -> u32 {
    PALETTE.with_borrow(|colors| colors.get(&hex).copied().unwrap_or(hex))
}

fn config_file() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|root| root.join("wavesink/gpui-theme"))
}

pub fn saved_id() -> Option<&'static str> {
    let choice = config_file().and_then(|path| std::fs::read_to_string(path).ok())?;
    if choice.trim() == "omarchy" {
        return Some("omarchy");
    }
    presets()
        .iter()
        .find(|theme| theme.id == choice.trim())
        .map(|theme| theme.id)
}

pub fn follow(omarchy: &crate::audio::OmarchyTheme) -> Preset {
    let keys = [
        "background",
        "accent",
        "bright_foreground",
        "lighter_background",
        "foreground",
        "muted",
        "dark_foreground",
        "dark_background",
        "selection",
        "light_foreground",
        "bright_blue",
        "green",
        "yellow",
        "red",
    ];
    let colors: BTreeMap<_, _> = keys
        .into_iter()
        .filter_map(|key| {
            let value = omarchy.colors.get(key)?.strip_prefix('#')?;
            Some((key, u32::from_str_radix(value, 16).ok()?))
        })
        .collect();
    let background = colors.get("background").copied().unwrap_or(MAIN);
    Preset {
        id: "omarchy",
        label: "Follow Omarchy",
        description: format!(
            "Tracks your current Omarchy desktop palette: {}.",
            omarchy.name
        ),
        mode: if luminance(background) > 0.5 {
            Mode::Light
        } else {
            Mode::Dark
        },
        colors,
    }
}

fn luminance(hex: u32) -> f32 {
    [(16, 0.2126), (8, 0.7152), (0, 0.0722)]
        .into_iter()
        .map(|(shift, weight)| {
            let value = ((hex >> shift) & 255) as f32 / 255.;
            weight
                * if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
        })
        .sum()
}

pub fn save(id: &str) -> std::io::Result<()> {
    let path = config_file().ok_or_else(|| std::io::Error::other("No configuration directory"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, id)
}

impl Preset {
    pub fn swatch(&self) -> [u32; 3] {
        [
            self.get("background", MAIN),
            self.get("accent", ACCENT),
            self.get("bright_foreground", FG),
        ]
    }

    fn get(&self, key: &str, otherwise: u32) -> u32 {
        self.colors.get(key).copied().unwrap_or(otherwise)
    }

    pub fn apply(&self, cx: &mut App) {
        let [background, accent, foreground] = self.swatch();
        let surface = self.get(
            "lighter_background",
            if self.id == "original" {
                SURFACE
            } else {
                background
            },
        );
        let muted = self.get("foreground", SECONDARY);
        let border = self.get("muted", self.get("dark_foreground", BORDER));
        let strong_border = self.get(
            "dark_foreground",
            if self.id == "original" { EDGE } else { muted },
        );
        let on_accent = if self.id == "original" {
            0xffffff
        } else {
            let contrast = |a: u32| {
                let (a, b) = (luminance(a), luminance(accent));
                (a.max(b) + 0.05) / (a.min(b) + 0.05)
            };
            if contrast(background) > contrast(foreground) {
                background
            } else {
                foreground
            }
        };
        let colors = [
            (MAIN, background),
            (
                SIDEBAR,
                self.get(
                    "dark_background",
                    if self.id == "original" {
                        SIDEBAR
                    } else {
                        background
                    },
                ),
            ),
            (SURFACE, surface),
            (
                HOVER,
                self.get(
                    "selection",
                    if self.id == "original" {
                        HOVER
                    } else {
                        surface
                    },
                ),
            ),
            (BORDER, border),
            (
                POPOVER,
                self.get(
                    "lighter_background",
                    if self.id == "original" {
                        POPOVER
                    } else {
                        background
                    },
                ),
            ),
            (EDGE, strong_border),
            (
                ACTIVE,
                self.get(
                    "selection",
                    if self.id == "original" {
                        ACTIVE
                    } else {
                        surface
                    },
                ),
            ),
            (ON_ACCENT, on_accent),
            (WARNING, self.get("yellow", WARNING)),
            (0x45454e, self.get("dark_foreground", 0x45454e)),
            (FG, foreground),
            (SECONDARY, muted),
            (
                MUTED,
                self.get(
                    "light_foreground",
                    if self.id == "original" { MUTED } else { muted },
                ),
            ),
            (ACCENT, accent),
            (
                ACCENT_FG,
                self.get(
                    "bright_blue",
                    if self.id == "original" {
                        ACCENT_FG
                    } else {
                        accent
                    },
                ),
            ),
            (ONLINE, self.get("green", ONLINE)),
            (DANGER, self.get("red", DANGER)),
        ];
        PALETTE.with_borrow_mut(|palette| *palette = colors.into());
        Theme::set_mode_now(self.mode, cx);
        theme(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::OmarchyTheme;

    #[test]
    fn follow_uses_current_palette_and_mode() {
        let mut desktop = OmarchyTheme {
            name: "tokyo-night".into(),
            colors: [
                ("background".into(), "#1a1b26".into()),
                ("accent".into(), "#7aa2f7".into()),
                ("bright_foreground".into(), "#c0caf5".into()),
            ]
            .into(),
        };
        let tokyo = follow(&desktop);
        assert_eq!(tokyo.swatch(), [0x1a1b26, 0x7aa2f7, 0xc0caf5]);
        assert!(matches!(tokyo.mode, Mode::Dark));

        desktop.name = "light".into();
        desktop.colors.insert("background".into(), "#f3efe8".into());
        let light = follow(&desktop);
        assert_eq!(light.swatch()[0], 0xf3efe8);
        assert!(matches!(light.mode, Mode::Light));
        assert!(light.description.contains("light"));
    }
}
