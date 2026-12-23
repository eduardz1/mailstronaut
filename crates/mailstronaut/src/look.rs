//! The colours and shapes of the application: Kit's default theme, with surfaces one can tell
//! apart and one accent.

use std::rc::Rc;

use gpui::component::{ActiveTheme as _, Theme, ThemeConfig};
use gpui::{App, Hsla};

/// Text on each of these keeps a contrast of at least 4.5 in both modes.
struct Look {
    /// Around the mail: folders, title and status.
    frame: &'static str,
    /// Lists and messages.
    page: &'static str,
    /// Lines, fields and notes that lie on a page.
    raised: &'static str,
    /// Menus and dialogs.
    popover: &'static str,
    border: &'static str,
    text: &'static str,
    quiet: &'static str,
    /// What is chosen, what is unread and the one button that matters most share this blue.
    accent: &'static str,
    accent_hover: &'static str,
    accent_pressed: &'static str,
    /// Behind a chosen row, which stays readable through it.
    chosen: &'static str,
    hover: &'static str,
    /// Kit writes warnings in this colour, and its own yellow is too pale to read on white.
    warning: &'static str,
}

const LIGHT: Look = Look {
    frame: "#f4f5f7",
    page: "#ffffff",
    raised: "#f1f3f6",
    popover: "#ffffff",
    border: "#e3e6eb",
    text: "#1a1d23",
    quiet: "#626a77",
    accent: "#2563eb",
    accent_hover: "#1d4ed8",
    accent_pressed: "#1e40af",
    chosen: "#2563eb1c",
    hover: "#f4f5f7",
    warning: "#a16207",
};
const DARK: Look = Look {
    frame: "#15171b",
    page: "#1b1e23",
    raised: "#262a31",
    popover: "#23272e",
    border: "#2c3038",
    text: "#e6e8ec",
    quiet: "#9aa2af",
    accent: "#2563eb",
    accent_hover: "#3b72ee",
    accent_pressed: "#1d4ed8",
    chosen: "#3b82f638",
    hover: "#22262c",
    warning: "#eab308",
};

impl Look {
    fn apply(&self, theme: &Rc<ThemeConfig>) -> Rc<ThemeConfig> {
        let mut theme = ThemeConfig::clone(theme);
        theme.radius = Some(8);
        theme.radius_lg = Some(12);
        let colors = &mut theme.colors;
        for (color, value) in [
            (&mut colors.background, self.page),
            (&mut colors.foreground, self.text),
            (&mut colors.border, self.border),
            (&mut colors.input, self.border),
            (&mut colors.muted, self.raised),
            (&mut colors.muted_foreground, self.quiet),
            (&mut colors.popover, self.popover),
            (&mut colors.popover_foreground, self.text),
            (&mut colors.group_box, self.raised),
            (&mut colors.list, self.page),
            (&mut colors.list_hover, self.hover),
            (&mut colors.list_active, self.chosen),
            (&mut colors.sidebar, self.frame),
            (&mut colors.sidebar_foreground, self.text),
            (&mut colors.sidebar_border, self.border),
            (&mut colors.sidebar_accent, self.chosen),
            (&mut colors.title_bar, self.frame),
            (&mut colors.title_bar_border, self.border),
            (&mut colors.status_bar, self.frame),
            (&mut colors.status_bar_border, self.border),
            (&mut colors.primary, self.accent),
            (&mut colors.primary_hover, self.accent_hover),
            (&mut colors.primary_active, self.accent_pressed),
            (&mut colors.primary_foreground, "#ffffff"),
            (&mut colors.ring, self.accent),
            (&mut colors.warning, self.warning),
        ] {
            *color = Some(value.into());
        }
        Rc::new(theme)
    }
}

/// Behind a deadline. The warning colour itself would be brown there.
pub fn attention(cx: &App) -> Hsla {
    let theme = cx.theme();
    let strength = if theme.mode.is_dark() { 0.16 } else { 0.32 };
    theme.yellow_light.opacity(strength)
}

/// Used if it is installed. What GPUI takes by itself on most desktops is `DejaVu Sans`, which is
/// so wide that a third of each subject does not fit.
const FONT: &str = "Inter";

pub fn init(cx: &mut App) {
    let font = cx
        .text_system()
        .all_font_names()
        .iter()
        .any(|name| name == FONT);
    Theme::update(cx, |theme| {
        theme.light_theme = LIGHT.apply(&theme.light_theme);
        theme.dark_theme = DARK.apply(&theme.dark_theme);
        for theme in [&mut theme.light_theme, &mut theme.dark_theme] {
            Rc::make_mut(theme).font_family = font.then(|| FONT.into());
        }
    });
}
