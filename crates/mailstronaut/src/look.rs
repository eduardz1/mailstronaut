//! The colours and shapes of the application: Kit's default theme, with surfaces one can tell
//! apart, one accent, and light that falls from the top of the window.

use std::rc::Rc;

use gpui::component::{ActiveTheme as _, Theme, ThemeConfig, oklch};
use gpui::{App, Background, BoxShadow, Hsla, linear_color_stop, linear_gradient, px, rgb};

/// Text on each of these keeps a contrast of at least 4.5 in both modes.
struct Look {
    /// Around the mail: folders, title and status.
    frame: &'static str,
    /// The top of the frame, where the light is.
    sky: u32,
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
    /// The one main button goes from the blue of the accent to the violet of the icon.
    main: &'static str,
    main_hover: &'static str,
    main_pressed: &'static str,
    /// Behind a chosen row, which stays readable through it.
    chosen: &'static str,
    hover: &'static str,
    /// Kit writes warnings in this colour, and its own yellow is too pale to read on white.
    warning: &'static str,
}

const LIGHT: Look = Look {
    frame: "#f4f5f7",
    sky: 0x00eb_eafc,
    page: "#ffffff",
    raised: "#f1f3f6",
    popover: "#ffffff",
    border: "#e3e6eb",
    text: "#1a1d23",
    quiet: "#5a6270",
    accent: "#2563eb",
    accent_hover: "#1d4ed8",
    accent_pressed: "#1e40af",
    main: "linear-gradient(100deg, #2563eb, #6d3ce0)",
    main_hover: "linear-gradient(100deg, #1d4ed8, #5b2bc9)",
    main_pressed: "linear-gradient(100deg, #1e40af, #4c1d95)",
    chosen: "#2563eb1c",
    hover: "#f4f5f7",
    warning: "#a16207",
};
const DARK: Look = Look {
    frame: "#15171b",
    sky: 0x0021_1f3c,
    page: "#1b1e23",
    raised: "#262a31",
    popover: "#23272e",
    border: "#2c3038",
    text: "#e6e8ec",
    quiet: "#a8b0bd",
    accent: "#2563eb",
    accent_hover: "#3b72ee",
    accent_pressed: "#1d4ed8",
    main: "linear-gradient(100deg, #2563eb, #6d3ce0)",
    main_hover: "linear-gradient(100deg, #2f6aeb, #7446e2)",
    main_pressed: "linear-gradient(100deg, #1d4ed8, #5b2bc9)",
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
            (&mut colors.button_primary, self.main),
            (&mut colors.button_primary_hover, self.main_hover),
            (&mut colors.button_primary_active, self.main_pressed),
            (&mut colors.ring, self.accent),
            (&mut colors.warning, self.warning),
        ] {
            *color = Some(value.into());
        }
        Rc::new(theme)
    }
}

/// The frame of the window under its light, which ends halfway down.
pub fn sky(cx: &App) -> Background {
    let look = if cx.theme().mode.is_dark() {
        &DARK
    } else {
        &LIGHT
    };
    linear_gradient(
        180.,
        linear_color_stop(rgb(look.sky), 0.),
        linear_color_stop(cx.theme().sidebar, 0.5),
    )
}

/// The light that the main button gives off.
pub fn glow(cx: &App) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(3.), cx.theme().primary.opacity(0.35)).blur_radius(px(12.))]
}

/// Light on the upper side of something round and shade on the lower. The middle, where the
/// letters are, has neither.
pub fn sunlit() -> [Background; 2] {
    let fall = |angle, color: Hsla| {
        linear_gradient(
            angle,
            linear_color_stop(color, 0.),
            linear_color_stop(color.opacity(0.), 0.4),
        )
    };
    [
        fall(160., gpui::white().opacity(0.25)),
        fall(340., gpui::black().opacity(0.09)),
    ]
}

/// The colour of the account that stands at this place in the configuration. They are far from each
/// other, from the blue of what is chosen and from the colours of deadlines.
pub fn account(place: usize, cx: &App) -> Hsla {
    const HUES: [f32; 5] = [195., 345., 150., 305., 50.];
    let light = if cx.theme().mode.is_dark() {
        0.76
    } else {
        0.58
    };
    oklch(light, 0.13, HUES[place % HUES.len()])
}

/// Around a sheet that is on its way over another.
pub fn edge(cx: &App) -> BoxShadow {
    let strength = if cx.theme().mode.is_dark() { 0.5 } else { 0.14 };
    BoxShadow::new(px(0.), px(0.), gpui::black().opacity(strength)).blur_radius(px(28.))
}

/// Behind a deadline. The warning colour itself would be brown there.
pub fn attention(cx: &App) -> Hsla {
    let theme = cx.theme();
    let strength = if theme.mode.is_dark() { 0.16 } else { 0.32 };
    theme.yellow_light.opacity(strength)
}

/// The colour of a deadline and what is behind its words, from 0, far away, to 1, today: from
/// amber to the red of a low sun. Most of the way is in the last days.
pub fn nearing(near: f32, cx: &App) -> (Hsla, Hsla) {
    let near = near.powi(3);
    let turn = |hue: f32| 48.0f32.mul_add(-near, hue);
    let chroma = 0.05f32.mul_add(near, 0.13);
    if cx.theme().mode.is_dark() {
        (
            oklch(0.08f32.mul_add(-near, 0.78), chroma, turn(80.)),
            oklch(0.37, 0.06f32.mul_add(near, 0.045), turn(90.)),
        )
    } else {
        (
            oklch(0.05f32.mul_add(-near, 0.62), chroma, turn(80.)),
            oklch(
                0.03f32.mul_add(-near, 0.94),
                0.02f32.mul_add(near, 0.06),
                turn(90.),
            ),
        )
    }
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
        // The bars have no one height, so what slides in begins at the top of the window.
        theme.sheet.margin_top = px(0.);
        theme.light_theme = LIGHT.apply(&theme.light_theme);
        theme.dark_theme = DARK.apply(&theme.dark_theme);
        for theme in [&mut theme.light_theme, &mut theme.dark_theme] {
            Rc::make_mut(theme).font_family = font.then(|| FONT.into());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brightness(color: gpui::Rgba) -> f32 {
        let part = |part: f32| {
            if part <= 0.040_45 {
                part / 12.92
            } else {
                ((part + 0.055) / 1.055).powf(2.4)
            }
        };
        0.7152f32.mul_add(
            part(color.g),
            0.2126f32.mul_add(part(color.r), 0.0722 * part(color.b)),
        )
    }

    fn contrast(one: gpui::Rgba, other: gpui::Rgba) -> f32 {
        let (one, other) = (brightness(one), brightness(other));
        (one.max(other) + 0.05) / (one.min(other) + 0.05)
    }

    #[test]
    fn quiet_text_stays_readable_where_the_light_is() {
        for look in [LIGHT, DARK] {
            let quiet = gpui::Rgba::try_from(look.quiet).expect("a color");
            for behind in [look.frame, look.page, look.raised] {
                let behind = gpui::Rgba::try_from(behind).expect("a color");
                assert!(contrast(quiet, behind) >= 4.5);
            }
            assert!(contrast(quiet, rgb(look.sky)) >= 5.0);
        }
    }
}
