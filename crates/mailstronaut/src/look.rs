//! The colours and shapes of the application. A [`Look`] has the few colours to choose, and the
//! others follow from them. What is built in is after the Kanagawa palettes: Dragon in the dark, and
//! in the light the inks of Lotus on white, as its paper is too yellow to fill a window with.

mod glass;
mod themes;

pub use themes::read;

use std::rc::Rc;

use gpui::component::{ActiveTheme as _, Colorize as _, Theme, ThemeConfig};
use gpui::{
    App, Background, BoxShadow, Global, Hsla, Rgba, SharedString, Window,
    WindowBackgroundAppearance, linear_color_stop, linear_gradient, px,
};

/// Text on each of the surfaces keeps a contrast of at least 4.5.
#[derive(Clone, PartialEq)]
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
    /// The one button that matters most.
    button: Hsla,
    unread: Hsla,
    /// A deadline today, and one far away.
    due: [Hsla; 2],
    accounts: Vec<Hsla>,
    /// Behind the initials of people.
    initials: Vec<Hsla>,
}

/// Colours that tell things apart.
#[derive(Clone, PartialEq)]
struct Inks {
    red: Hsla,
    yellow: Hsla,
    green: Hsla,
    cyan: Hsla,
    blue: Hsla,
    violet: Hsla,
}

impl Inks {
    /// The first ones are far from the blue of what is chosen and from the colours of deadlines.
    fn accounts(&self) -> Vec<Hsla> {
        let coral = mix(self.yellow, self.red, 0.4);
        vec![self.green, self.violet, coral, self.cyan, self.yellow]
    }

    fn initials(&self) -> Vec<Hsla> {
        let Self {
            red,
            yellow,
            green,
            cyan,
            blue,
            violet,
        } = *self;
        let coral = mix(red, yellow, 0.5);
        vec![red, yellow, green, cyan, blue, violet, coral]
    }
}

/// The colours of both modes.
#[derive(PartialEq)]
pub struct Looks {
    light: Look,
    dark: Look,
    /// How opaque the window is.
    opacity: f32,
    /// Whether it is opaque anyway while it fills the screen.
    solid_when_full: bool,
    /// Why one that was asked for is not among them.
    pub problem: Option<String>,
}

impl Global for Looks {}

/// Whether the window fills the screen. Then there is no desktop behind it, only other windows.
struct Full(bool);

impl Global for Full {}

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

/// Something of `color` that has gone this part of the way to another.
fn mix(color: Hsla, other: Hsla, part: f32) -> Hsla {
    other.mix_oklab(color, part)
}

impl Look {
    /// Words on something of this colour: as the page or as the text, whichever is clearer. Where
    /// these are close to each other neither may be, but white or black always is.
    fn on(&self, color: Hsla) -> Hsla {
        let clearer = |one, other| {
            if contrast(one, color) > contrast(other, color) {
                one
            } else {
                other
            }
        };
        let words = clearer(self.page, self.text);
        if contrast(words, color) >= 4.5 {
            words
        } else {
            clearer(gpui::white(), gpui::black())
        }
    }

    fn apply(&self, theme: &Rc<ThemeConfig>, glass: bool) -> Rc<ThemeConfig> {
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
        // What is behind glass takes some of the contrast, and can have any colour, so that lines
        // on it have to be stronger or weaker than whatever it is.
        let on_glass = |color, part| {
            if glass {
                self.text.opacity(part)
            } else {
                color
            }
        };
        let quiet = towards_text(self.quiet, if glass { 0.45 } else { 0. });
        let border = on_glass(self.border, 0.12);
        let input = on_glass(towards_text(self.border, 0.06), 0.18);
        let hover = on_glass(self.hover, 0.07);
        // It lies over a row, which stays readable through it.
        let chosen = self.accent.opacity(0.2);
        for (color, value) in [
            (&mut colors.background, self.page),
            (&mut colors.foreground, self.text),
            (&mut colors.border, border),
            (&mut colors.input, input),
            (&mut colors.muted, self.raised),
            (&mut colors.muted_foreground, quiet),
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
            (&mut colors.list_hover, hover),
            (&mut colors.list_active, chosen),
            (&mut colors.selection, self.accent.opacity(0.3)),
            (&mut colors.sidebar, on_glass(self.frame, 0.)),
            (&mut colors.sidebar_foreground, self.text),
            (&mut colors.sidebar_border, border),
            (&mut colors.sidebar_accent, chosen),
            (&mut colors.title_bar, self.frame),
            (&mut colors.title_bar_border, border),
            (&mut colors.status_bar, on_glass(self.frame, 0.)),
            (&mut colors.status_bar_border, border),
            (&mut colors.switch, self.quiet.mix_oklab(self.page, 0.75)),
            (&mut colors.switch_thumb, self.page),
            (&mut colors.tab_bar_segmented, self.raised),
            // What it stands on is not everywhere a page.
            (&mut colors.scrollbar, self.page.opacity(0.)),
            (&mut colors.scrollbar_thumb, self.quiet.opacity(0.35)),
            (&mut colors.scrollbar_thumb_hover, self.quiet.opacity(0.6)),
            (&mut colors.primary, self.button),
            (&mut colors.primary_hover, towards_text(self.button, 0.15)),
            (
                &mut colors.primary_active,
                self.page.mix_oklab(self.button, 0.2),
            ),
            (&mut colors.primary_foreground, self.on(self.button)),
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

fn opacity(cx: &App) -> f32 {
    let looks = cx.global::<Looks>();
    if looks.solid_when_full && cx.global::<Full>().0 {
        1.
    } else {
        looks.opacity
    }
}

/// Let as much show through this window as is set. Below everything lies either [`sky`] or
/// [`page`], and only one of them, as two would let less through.
pub fn see_through(window: &Window, cx: &App) {
    window.set_background_appearance(if is_glass(cx) {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::Opaque
    });
}

pub fn is_glass(cx: &App) -> bool {
    opacity(cx) < 1.
}

/// Behind the list. Letters and what one writes are on paper, through which nothing shows.
pub fn page(cx: &App) -> Hsla {
    look(cx).page.opacity(opacity(cx))
}

/// Between chosen rows, and around the pictures on them. On glass there is none.
pub fn gap(cx: &App) -> Hsla {
    look(cx).page.opacity(if is_glass(cx) { 0. } else { 1. })
}

/// The frame of the window under its light, which ends halfway down.
pub fn sky(cx: &App) -> Background {
    let (look, opacity) = (look(cx), opacity(cx));
    linear_gradient(
        180.,
        linear_color_stop(look.raised.opacity(opacity), 0.),
        linear_color_stop(look.frame.opacity(opacity), 0.5),
    )
}

/// The light that the main button gives off.
pub fn glow(cx: &App) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(2.), look(cx).button.opacity(0.2)).blur_radius(px(10.))]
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
        #[expect(
            clippy::cast_possible_truncation,
            reason = "It only has to be the same each time."
        )]
        let ink = self.initials[person as usize % self.initials.len()];
        // Strong enough to stand out from a chosen row, which has a tint of its own.
        let behind = ink.mix_oklab(self.page, 0.45);
        // As much of the ink as can be read.
        let mut initials = [0.65, 0.5, 0.35, 0.2, 0.]
            .into_iter()
            .map(|text| mix(ink, self.text, 1. - text));
        let readable = |ink: &Hsla| contrast(*ink, behind) >= 4.5;
        (
            behind,
            initials.find(readable).unwrap_or_else(|| self.on(behind)),
        )
    }

    /// The colour of a deadline and what is behind its words, from 0, far away, to 1, today. Most
    /// of the way is in the last days.
    fn nearing(&self, near: f32) -> (Hsla, Hsla) {
        let color = mix(self.due[1], self.due[0], near.powi(3));
        let strength = 0.05f32.mul_add(near, 0.2);
        let behind = |part| color.mix_oklab(self.page, strength * part);
        let mut behind = [1., 0.75, 0.5, 0.25].map(behind).into_iter();
        let readable = behind.find(|behind| contrast(self.text, *behind) >= 4.5);
        let behind = readable.unwrap_or(self.page);
        // A thin line needs more than a surface to be seen.
        let seen = [0., 0.15, 0.3, 0.45].map(|text| self.text.mix_oklab(color, text));
        let clear = |line: &&Hsla| contrast(**line, behind) >= 3.;
        (*seen.iter().find(clear).unwrap_or(&self.text), behind)
    }
}

/// The colour of the account that stands at this place in the configuration.
pub fn account(place: usize, cx: &App) -> Hsla {
    let accounts = &look(cx).accounts;
    accounts[place % accounts.len()]
}

pub fn unread(cx: &App) -> Hsla {
    look(cx).unread
}

/// Around a sheet that is on its way over another. One would see it through glass.
pub fn edge(cx: &App) -> BoxShadow {
    let strength = match cx.theme().mode.is_dark() {
        _ if is_glass(cx) => 0.,
        true => 0.5,
        false => 0.14,
    };
    BoxShadow::new(px(0.), px(0.), gpui::black().opacity(strength)).blur_radius(px(28.))
}

/// Behind a deadline whose day is not known.
pub fn attention(cx: &App) -> Hsla {
    nearing(0., cx).1
}

/// The colour of a deadline and what is behind its words, from 0, far away, to 1, today.
pub fn nearing(near: f32, cx: &App) -> (Hsla, Hsla) {
    let (color, behind) = look(cx).nearing(near);
    let behind = if is_glass(cx) {
        color.opacity(0.25)
    } else {
        behind
    };
    (color, behind)
}

/// The colours of the drawings in `assets/scenes`, as a style sheet.
pub fn scene(cx: &App) -> String {
    look(cx).scene()
}

#[cfg(test)]
pub fn scenes() -> [String; 2] {
    let Looks { light, dark, .. } = themes::built_in();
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
    let names = cx.text_system().all_font_names();
    let font = names.iter().any(|name| name == FONT);
    Theme::update(cx, |theme| {
        // The bars have no one height, so what slides in begins at the top of the window.
        theme.sheet.margin_top = px(0.);
        for theme in [&mut theme.light_theme, &mut theme.dark_theme] {
            Rc::make_mut(theme).font_family = font.then(|| FONT.into());
        }
    });
    cx.set_global(Full(false));
    put_on(themes::built_in(), cx);
}

/// Take these colours. They are seen once the mode is set again.
fn put_on(looks: Looks, cx: &mut App) {
    cx.set_global(looks);
    let (looks, glass, theme) = (cx.global::<Looks>(), is_glass(cx), cx.theme());
    let light = looks.light.apply(&theme.light_theme, glass);
    let dark = looks.dark.apply(&theme.dark_theme, glass);
    Theme::update(cx, |theme| {
        theme.light_theme = light;
        theme.dark_theme = dark;
    });
}

/// Follow whether the window fills the screen.
pub fn fit(window: &mut Window, cx: &mut App) {
    let full = window.is_maximized() || window.is_fullscreen();
    let glass = is_glass(cx);
    cx.set_global(Full(full));
    if glass != is_glass(cx) {
        let looks = cx.remove_global::<Looks>();
        put_on(looks, cx);
        Theme::change(cx.theme().mode, Some(window), cx);
    }
}

/// Change to these colours if they are others. Whether they are.
pub fn change(looks: Looks, window: &mut Window, cx: &mut App) -> bool {
    let other = *cx.global::<Looks>() != looks;
    if other {
        put_on(looks, cx);
        Theme::change(cx.theme().mode, Some(window), cx);
    }
    other
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What has to hold for any theme.
    pub(super) fn is_readable(look: &Look) {
        for behind in [look.frame, look.page, look.raised, look.popover] {
            assert!(contrast(look.quiet, behind) >= 4.5, "{behind:?}");
        }
        assert!(contrast(look.on(look.button), look.button) >= 4.5);
        assert!(contrast(look.warning, look.page) >= 4.5);
        for person in 0..look.initials.len() as u64 {
            let (behind, initials) = look.face(person);
            assert!(contrast(initials, behind) >= 4.5, "{person}");
        }
        for near in [0., 0.5, 1.] {
            let (ring, behind) = look.nearing(near);
            assert!(contrast(look.text, behind) >= 4.5, "{near}");
            assert!(contrast(ring, behind) >= 3., "{near}");
        }
    }

    #[test]
    fn words_stay_readable_on_everything_they_stand_on() {
        let Looks { light, dark, .. } = themes::built_in();
        is_readable(&light);
        is_readable(&dark);
    }
}
