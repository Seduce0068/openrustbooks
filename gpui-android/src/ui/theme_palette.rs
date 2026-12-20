//! UI-independent color palette derived from the persisted reader theme.

use crate::persistence::Theme;

/// Palette used by the GPUI root view for both bookshelf and reader screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub background: u32,
    pub surface: u32,
    pub text: u32,
    pub muted_text: u32,
    pub accent: u32,
    pub accent_text: u32,
    pub border: u32,
}

impl ThemePalette {
    pub const fn for_theme(theme: Theme) -> Self {
        match theme {
            Theme::Dark => Self {
                background: 0x1e1e2e,
                surface: 0x313244,
                text: 0xf5f5f5,
                muted_text: 0xa6adc8,
                accent: 0x89b4fa,
                accent_text: 0x1e1e2e,
                border: 0x45475a,
            },
            Theme::Light => Self {
                background: 0xffffff,
                surface: 0xf3f4f6,
                text: 0x1f2328,
                muted_text: 0x57606a,
                accent: 0x0969da,
                accent_text: 0xffffff,
                border: 0xd0d7de,
            },
            Theme::Sepia => Self {
                background: 0xf4ecd8,
                surface: 0xe8dcbf,
                text: 0x3b2f2f,
                muted_text: 0x6b5b4b,
                accent: 0x8b5e3c,
                accent_text: 0xffffff,
                border: 0xc9b896,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_are_distinct_and_readable() {
        let dark = ThemePalette::for_theme(Theme::Dark);
        let light = ThemePalette::for_theme(Theme::Light);
        let sepia = ThemePalette::for_theme(Theme::Sepia);
        assert_ne!(dark.background, light.background);
        assert_ne!(light.background, sepia.background);
        assert_ne!(dark.text, dark.background);
        assert_ne!(light.text, light.background);
        assert_ne!(sepia.text, sepia.background);
        assert_ne!(dark.accent, dark.accent_text);
    }
}
