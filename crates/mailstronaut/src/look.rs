//! The colours and shapes of the application, after the Kanagawa palettes: Dragon in the dark, and
//! in the light the inks of Lotus on white, as its paper is too yellow to fill a window with. A [`Look`] has the few colours to choose; the others follow from them.

use std::rc::Rc;

use gpui::component::{ActiveTheme as _, Colorize as _, Theme, ThemeConfig};
use gpui::{
    App, Background, BoxShadow, Global, Hsla, Rgba, SharedString, linear_color_stop,
    linear_gradient, px, rgb,
};

/// Text on each of the surfaces keeps a contrast of at least 4.5 in both modes.
#[derive(Clone)]
struct Look {
    /// Around the mail: folders, title and status.
    frame: Hsla,
    /// Lists and messages.
    page: Hsla,
    /// Lines, fields and notes that lie on a page, and the top of the frame, where the light is.
    raised: Hsla,
    /// Menus and dialogs.
    popover: Hsla,
    hover: Hsla,
    border: Hsla,
    text: Hsla,
    quiet: Hsla,
    /// What is chosen.
    accent: Hsla,
    warning: Hsla,
    inks: Inks,
}

/// Colours that tell things apart.
#[derive(Clone)]
struct Inks {
    red: Hsla,
    yellow: Hsla,
    green: Hsla,
    cyan: Hsla,
    /// Also what is unread, and the one button that matters most.
    blue: Hsla,
    violet: Hsla,
}

struct Looks {
    light: Look,
    dark: Look,
}

impl Global for Looks {}

impl Looks {
    fn kanagawa() -> Self {
        let color = |hex| Hsla::from(rgb(hex));
        Self {
            light: Look {
                frame: color(0x00f3_f3f3),
                page: color(0x00fe_fefe),
                raised: color(0x00ee_eef3),
                popover: color(0x00ff_ffff),
                hover: color(0x00f4_f4f6),
                border: color(0x00e1_e1e5),
                text: color(0x0025_2530),
                quiet: color(0x005f_5f6a),
                accent: color(0x004d_699b),
                warning: color(0x00a7_5800),
                inks: Inks {
                    red: color(0x00c8_4053),
                    yellow: color(0x00d9_9a1e),
                    green: color(0x006f_894e),
                    cyan: color(0x004e_8c87),
                    blue: color(0x004d_699b),
                    violet: color(0x0076_6190),
                },
            },
            dark: Look {
                frame: color(0x0012_120f),
                page: color(0x0018_1616),
                raised: color(0x0021_201e),
                popover: color(0x001d_1c19),
                hover: color(0x0022_2020),
                border: color(0x002b_2a29),
                text: color(0x00e6_e6e6),
                quiet: color(0x008a_8f93),
                accent: color(0x008b_a4b0),
                warning: color(0x00ff_9e3b),
                inks: Inks {
                    red: color(0x00e4_6876),
                    yellow: color(0x00e6_c384),
                    green: color(0x0087_a987),
                    cyan: color(0x007a_a89f),
                    blue: color(0x007f_b4ca),
                    violet: color(0x0093_8aa9),
                },
            },
        }
    }
}

/// How light a colour is to the eye.
fn brightness(color: Hsla) -> f32 {
    let part = |part: f32| {
        if part <= 0.040_45 {
            part / 12.92
        } else {
            ((part + 0.055) / 1.055).powf(2.4)
        }
    };
    let color = Rgba::from(color);
    0.7152f32.mul_add(
        part(color.g),
        0.2126f32.mul_add(part(color.r), 0.0722 * part(color.b)),
    )
}

fn contrast(one: Hsla, other: Hsla) -> f32 {
    let (one, other) = (brightness(one), brightness(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

impl Look {
    /// Words on something of this colour: as the page or as the text, whichever is clearer.
    fn on(&self, color: Hsla) -> Hsla {
        let [page, text] = [self.page, self.text].map(|words| contrast(words, color));
        if page > text { self.page } else { self.text }
    }

    fn apply(&self, theme: &Rc<ThemeConfig>) -> Rc<ThemeConfig> {
        let mut theme = ThemeConfig::clone(theme);
        theme.radius = Some(8);
        theme.radius_lg = Some(12);
        let inks = &self.inks;
        // Kit has no other way to set these. What is not set follows from what is.
        let base = serde_json::json!({
            "base.red": written(inks.red),
            "base.yellow": written(inks.yellow),
            "base.green": written(inks.green),
            "base.cyan": written(inks.cyan),
            "base.blue": written(inks.blue),
            "base.magenta": written(inks.violet),
        });
        theme.colors = serde_json::from_value(base).unwrap_or_default();
        let colors = &mut theme.colors;
        let towards_text = |color: Hsla, part| self.text.mix_oklab(color, part);
        // It lies over a row, which stays readable through it.
        let chosen = self.accent.opacity(0.2);
        for (color, value) in [
            (&mut colors.background, self.page),
            (&mut colors.foreground, self.text),
            (&mut colors.border, self.border),
            (&mut colors.input, towards_text(self.border, 0.06)),
            (&mut colors.muted, self.raised),
            (&mut colors.muted_foreground, self.quiet),
            (&mut colors.secondary, self.raised),
            (&mut colors.secondary_foreground, self.text),
            (&mut colors.secondary_hover, towards_text(self.raised, 0.05)),
            (
                &mut colors.secondary_active,
                towards_text(self.raised, 0.12),
            ),
            (&mut colors.accent, self.hover),
            (&mut colors.accent_foreground, self.text),
            (&mut colors.popover, self.popover),
            (&mut colors.popover_foreground, self.text),
            (&mut colors.group_box, self.raised),
            (&mut colors.list, self.page),
            (&mut colors.list_hover, self.hover),
            (&mut colors.list_active, chosen),
            (&mut colors.selection, self.accent.opacity(0.3)),
            (&mut colors.sidebar, self.frame),
            (&mut colors.sidebar_foreground, self.text),
            (&mut colors.sidebar_border, self.border),
            (&mut colors.sidebar_accent, chosen),
            (&mut colors.title_bar, self.frame),
            (&mut colors.title_bar_border, self.border),
            (&mut colors.status_bar, self.frame),
            (&mut colors.status_bar_border, self.border),
            (&mut colors.switch, self.quiet.mix_oklab(self.page, 0.75)),
            (&mut colors.switch_thumb, self.page),
            (&mut colors.tab_bar_segmented, self.raised),
            // What it stands on is not everywhere a page.
            (&mut colors.scrollbar, self.page.opacity(0.)),
            (&mut colors.scrollbar_thumb, self.quiet.opacity(0.35)),
            (&mut colors.scrollbar_thumb_hover, self.quiet.opacity(0.6)),
            (&mut colors.primary, inks.blue),
            (&mut colors.primary_hover, towards_text(inks.blue, 0.15)),
            (
                &mut colors.primary_active,
                self.page.mix_oklab(inks.blue, 0.2),
            ),
            (&mut colors.primary_foreground, self.on(inks.blue)),
            (&mut colors.link, inks.blue),
            (&mut colors.ring, self.accent),
            (&mut colors.warning, self.warning),
            (&mut colors.danger, inks.red),
            (&mut colors.success, inks.green),
            (&mut colors.info, inks.blue),
        ] {
            *color = Some(written(value));
        }
        Rc::new(theme)
    }
}

/// A colour as a theme has it.
fn written(color: Hsla) -> SharedString {
    format!("#{:08x}", u32::from(Rgba::from(color))).into()
}

fn look(cx: &App) -> &Look {
    let looks = cx.global::<Looks>();
    if cx.theme().mode.is_dark() {
        &looks.dark
    } else {
        &looks.light
    }
}

/// The frame of the window under its light, which ends halfway down.
pub fn sky(cx: &App) -> Background {
    let look = look(cx);
    linear_gradient(
        180.,
        linear_color_stop(look.raised, 0.),
        linear_color_stop(look.frame, 0.5),
    )
}

/// The light that the main button gives off.
pub fn glow(cx: &App) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(2.), look(cx).inks.blue.opacity(0.2)).blur_radius(px(10.))]
}

/// Behind somebody's initials, and the initials. The same `person` always has the same.
pub fn face(person: &str, cx: &App) -> (Hsla, Hsla) {
    look(cx).face(gpui::hash(&person))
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
        fall(160., gpui::white().opacity(0.28)),
        fall(340., gpui::black().opacity(0.12)),
    ]
}

/// Below something small that lies on a row.
pub fn lying(cx: &App) -> BoxShadow {
    let strength = if cx.theme().mode.is_dark() { 0.45 } else { 0.2 };
    BoxShadow::new(px(0.), px(1.), gpui::black().opacity(strength)).blur_radius(px(3.))
}

impl Look {
    fn face(&self, person: u64) -> (Hsla, Hsla) {
        let Inks {
            red,
            yellow,
            green,
            cyan,
            blue,
            violet,
        } = self.inks;
        let inks = [
            red,
            yellow,
            green,
            cyan,
            blue,
            violet,
            red.mix_oklab(yellow, 0.5),
        ];
        #[expect(
            clippy::cast_possible_truncation,
            reason = "It only has to be the same each time."
        )]
        let ink = inks[person as usize % inks.len()];
        // Strong enough to stand out from a chosen row, which has a tint of its own.
        let behind = ink.mix_oklab(self.page, 0.45);
        // As much of the ink as can be read.
        let initials = [0.35, 0.5, 0.65, 0.8, 1.].map(|text| self.text.mix_oklab(ink, text));
        let readable = |ink: &&Hsla| contrast(**ink, behind) >= 4.5;
        (
            behind,
            *initials.iter().find(readable).unwrap_or(&self.text),
        )
    }

    /// The colour of a deadline and what is behind its words, from 0, far away, to 1, today. Most
    /// of the way is in the last days.
    fn nearing(&self, near: f32) -> (Hsla, Hsla) {
        let color = self.inks.red.mix_oklab(self.inks.yellow, near.powi(3));
        let behind = color.mix_oklab(self.page, 0.05f32.mul_add(near, 0.2));
        // A thin line needs more than a surface to be seen.
        let seen = [0., 0.15, 0.3, 0.45].map(|text| self.text.mix_oklab(color, text));
        let clear = |line: &&Hsla| contrast(**line, behind) >= 3.;
        (*seen.iter().find(clear).unwrap_or(&self.text), behind)
    }
}

/// The colour of the account that stands at this place in the configuration. The first ones are
/// far from the blue of what is chosen and from the colours of deadlines.
pub fn account(place: usize, cx: &App) -> Hsla {
    let Inks {
        red,
        yellow,
        green,
        cyan,
        violet,
        ..
    } = look(cx).inks;
    [green, violet, red.mix_oklab(yellow, 0.4), cyan, yellow][place % 5]
}

/// Around a sheet that is on its way over another.
pub fn edge(cx: &App) -> BoxShadow {
    let strength = if cx.theme().mode.is_dark() { 0.5 } else { 0.14 };
    BoxShadow::new(px(0.), px(0.), gpui::black().opacity(strength)).blur_radius(px(28.))
}

/// Behind a deadline whose day is not known.
pub fn attention(cx: &App) -> Hsla {
    look(cx).nearing(0.).1
}

/// The colour of a deadline and what is behind its words, from 0, far away, to 1, today.
pub fn nearing(near: f32, cx: &App) -> (Hsla, Hsla) {
    look(cx).nearing(near)
}

/// The colours of the drawings in `assets/scenes`, as a style sheet.
pub fn scene(cx: &App) -> String {
    look(cx).scene()
}

#[cfg(test)]
pub fn scenes() -> [String; 2] {
    let Looks { light, dark } = Looks::kanagawa();
    [light.scene(), dark.scene()]
}

impl Look {
    fn scene(&self) -> String {
        let Inks {
            yellow,
            blue,
            violet,
            ..
        } = self.inks;
        let dark = brightness(self.page) < 0.2;
        let line = violet.mix_oklab(self.page, 0.7);
        let suit = self
            .text
            .mix_oklab(self.popover, if dark { 0.85 } else { 0.02 });
        let shade = violet.mix_oklab(suit, 0.35);
        let [glow, low, star, line, suit, shade, visor, blue] = [
            violet,
            self.raised,
            yellow,
            line,
            suit,
            shade,
            self.frame.mix_oklab(gpui::black(), 0.25),
            blue,
        ]
        .map(|color| {
            let color = Rgba::from(color);
            format!("#{:06x}", u32::from(color) >> 8)
        });
        format!(
            ".glow{{fill:{glow}}}.high{{stop-color:{glow}}}.low{{stop-color:{low}}}.star{{fill:{star}}}\
         .line,.edge{{fill:none;stroke:{line}}}.suit{{fill:{suit};stroke:{line}}}\
         .shade{{fill:{shade};stroke:{line}}}.limb{{fill:none;stroke:{suit}}}.visor{{fill:{visor}}}\
         .seal{{fill:none;stroke:{suit}}}.accent{{fill:{blue}}}.paper{{fill:{suit};stroke:{blue}}}\
         .fold{{fill:none;stroke:{blue}}}"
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
    let looks = Looks::kanagawa();
    Theme::update(cx, |theme| {
        // The bars have no one height, so what slides in begins at the top of the window.
        theme.sheet.margin_top = px(0.);
        theme.light_theme = looks.light.apply(&theme.light_theme);
        theme.dark_theme = looks.dark.apply(&theme.dark_theme);
        for theme in [&mut theme.light_theme, &mut theme.dark_theme] {
            Rc::make_mut(theme).font_family = font.then(|| FONT.into());
        }
    });
    cx.set_global(looks);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_stay_readable_on_everything_they_stand_on() {
        let Looks { light, dark } = Looks::kanagawa();
        for look in [light, dark] {
            for behind in [look.frame, look.page, look.raised, look.popover] {
                assert!(contrast(look.quiet, behind) >= 4.5, "{behind:?}");
            }
            let off = look.quiet.mix_oklab(look.page, 0.75);
            assert!(contrast(off, look.page) >= 3. && contrast(off, look.raised) >= 3.);
            let main = look.inks.blue;
            assert!(contrast(look.on(main), main) >= 4.5);
            assert!(contrast(look.warning, look.page) >= 4.5);
            for person in 0..7 {
                let (behind, initials) = look.face(person);
                assert!(contrast(initials, behind) >= 4.5, "{person}");
            }
            for near in [0., 0.5, 1.] {
                let (ring, behind) = look.nearing(near);
                assert!(contrast(look.text, behind) >= 7., "{near}");
                assert!(contrast(ring, behind) >= 3., "{near}");
            }
        }
    }
}
