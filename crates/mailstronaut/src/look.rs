//! The application's colours: Kit's default theme, with one accent.

use std::rc::Rc;

use gpui::App;
use gpui::component::{Theme, ThemeConfig};

/// What is chosen, what is unread and the one button that matters most share this blue. Text
/// on it, and it on the page, keep a contrast of at least 4.5 in both modes.
const LIGHT: Accent = Accent {
    fill: "#2563eb",
    hover: "#1d4ed8",
    pressed: "#1e40af",
    chosen: "#2563eb1c",
    warning: "#a16207",
};
const DARK: Accent = Accent {
    fill: "#2563eb",
    hover: "#3b72ee",
    pressed: "#1d4ed8",
    chosen: "#3b82f638",
    warning: "#eab308",
};

struct Accent {
    fill: &'static str,
    hover: &'static str,
    pressed: &'static str,
    /// Behind a chosen row, which stays readable through it.
    chosen: &'static str,
    /// Kit writes warnings in this colour, and its own yellow is too pale to read on white.
    warning: &'static str,
}

impl Accent {
    fn apply(&self, theme: &Rc<ThemeConfig>) -> Rc<ThemeConfig> {
        let mut theme = ThemeConfig::clone(theme);
        let colors = &mut theme.colors;
        for (color, value) in [
            (&mut colors.primary, self.fill),
            (&mut colors.primary_hover, self.hover),
            (&mut colors.primary_active, self.pressed),
            (&mut colors.primary_foreground, "#ffffff"),
            (&mut colors.ring, self.fill),
            (&mut colors.list_active, self.chosen),
            (&mut colors.sidebar_accent, self.chosen),
            (&mut colors.warning, self.warning),
        ] {
            *color = Some(value.into());
        }
        Rc::new(theme)
    }
}

pub fn init(cx: &mut App) {
    Theme::update(cx, |theme| {
        theme.light_theme = LIGHT.apply(&theme.light_theme);
        theme.dark_theme = DARK.apply(&theme.dark_theme);
    });
}
