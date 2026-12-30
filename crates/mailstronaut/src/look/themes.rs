//! The built-in colours, and those from theme files over them.

use std::path::Path;

use gpui::{Hsla, black, rgb};
use mailstronaut_config::theme::{self, Color, Colors};
use tokio_util::sync::CancellationToken;

use super::{Inks, Look, Looks, brightness, contrast, glass, mix};

fn dragon() -> Colors {
    Colors {
        window: Some(Color(0x0012_120f)),
        page: Some(Color(0x0018_1616)),
        raised: Some(Color(0x0021_201e)),
        menu: Some(Color(0x001d_1c19)),
        hover: Some(Color(0x0022_2020)),
        border: Some(Color(0x002b_2a29)),
        text: Some(Color(0x00e6_e6e6)),
        secondary_text: Some(Color(0x008a_8f93)),
        accent: Some(Color(0x008b_a4b0)),
        warning: Some(Color(0x00ff_9e3b)),
        red: Some(Color(0x00e4_6876)),
        yellow: Some(Color(0x00e6_c384)),
        green: Some(Color(0x0087_a987)),
        cyan: Some(Color(0x007a_a89f)),
        blue: Some(Color(0x007f_b4ca)),
        violet: Some(Color(0x0093_8aa9)),
        ..Colors::default()
    }
}

fn lotus() -> Colors {
    Colors {
        window: Some(Color(0x00f3_f3f3)),
        page: Some(Color(0x00fe_fefe)),
        raised: Some(Color(0x00ee_eef3)),
        menu: Some(Color(0x00ff_ffff)),
        hover: Some(Color(0x00f4_f4f6)),
        border: Some(Color(0x00e1_e1e5)),
        text: Some(Color(0x0025_2530)),
        secondary_text: Some(Color(0x005f_5f6a)),
        accent: Some(Color(0x004d_699b)),
        warning: Some(Color(0x00a7_5800)),
        red: Some(Color(0x00c8_4053)),
        yellow: Some(Color(0x00d9_9a1e)),
        green: Some(Color(0x006f_894e)),
        cyan: Some(Color(0x004e_8c87)),
        blue: Some(Color(0x004d_699b)),
        violet: Some(Color(0x0076_6190)),
        ..Colors::default()
    }
}

pub(super) fn built_in() -> Looks {
    Looks {
        light: look(&Colors::default(), &lotus()),
        dark: look(&Colors::default(), &dragon()),
        opacity: 1.,
        solid_when_full: true,
        problem: None,
    }
}

/// The themes with these names from `folder`. One that cannot be used changes nothing.
pub async fn read(
    folder: &Path,
    wanted: &mailstronaut_config::Theme,
    executable: &Path,
    cancel: &CancellationToken,
) -> Looks {
    let mut looks = built_in();
    if wanted.opacity < 1. && matches!(tokio::task::spawn_blocking(glass::blurs).await, Ok(true)) {
        #[expect(clippy::cast_possible_truncation, reason = "It is from 0 to 1.")]
        let opacity = wanted.opacity as f32;
        looks.opacity = opacity;
        looks.solid_when_full = wanted.opaque_when_maximized;
    }
    for (name, dark) in [(&wanted.light, false), (&wanted.dark, true)] {
        let Some(name) = name else { continue };
        let read = theme::load(folder, name, executable, cancel).await;
        match read.and_then(|colors| chosen(&colors, dark)) {
            Ok(look) if dark => looks.dark = look,
            Ok(look) => looks.light = look,
            Err(error) => {
                let problem = format!("The theme \"{name}\" is not used: {error}.");
                looks.problem.get_or_insert(problem);
            }
        }
    }
    looks
}

/// Messages have white or dark paper after the mode, so a theme has to be of the same kind.
fn chosen(colors: &Colors, dark: bool) -> Result<Look, String> {
    let look = look(colors, &if dark { dragon() } else { lotus() });
    if (brightness(look.page) < brightness(look.text)) == dark {
        Ok(look)
    } else if dark {
        Err("its page is lighter than its text, so it can only be theme.light".into())
    } else {
        Err("its page is darker than its text, so it can only be theme.dark".into())
    }
}

/// A theme that only names some colours changes only these. One with a page of its own gets all
/// surfaces from that, as those that are built in would not go with it.
fn look(own: &Colors, base: &Colors) -> Look {
    let solid = |color: Color| Hsla::from(rgb(color.0));
    let first = |one: Option<Color>, other: Option<Color>| solid(one.or(other).unwrap_or_default());
    let page = first(own.page, base.page);
    let text = first(own.text, base.text);
    let dark = brightness(page) < brightness(text);
    let rest = &if own.page.is_some() {
        Colors::default()
    } else {
        base.clone()
    };
    let surface =
        |own: Option<Color>, rest: Option<Color>, made: Hsla| own.or(rest).map_or(made, solid);
    let around = mix(page, black(), if dark { 0.2 } else { 0.045 });
    let frame = surface(own.window, rest.window, around);
    let raised = surface(own.raised, rest.raised, mix(page, text, 0.05));
    let popover = surface(own.menu, rest.menu, mix(page, text, 0.03));
    let quiet = rest.secondary_text.filter(|_| own.text.is_none());
    let quiet = surface(own.secondary_text, quiet, mix(text, page, 0.35));
    let inks = Inks {
        red: first(own.red, base.red),
        yellow: first(own.yellow, base.yellow),
        green: first(own.green, base.green),
        cyan: first(own.cyan, base.cyan),
        blue: first(own.blue, base.blue),
        violet: first(own.violet, base.violet),
    };
    let role = |own: Option<Color>, ink: Hsla| own.map_or(ink, solid);
    let several = |own: &Option<Vec<Color>>, inks: Vec<Hsla>| {
        own.as_ref()
            .map_or(inks, |own| own.iter().copied().map(solid).collect())
    };
    Look {
        frame,
        page,
        raised,
        popover,
        hover: surface(own.hover, rest.hover, mix(page, text, 0.05)),
        border: surface(own.border, rest.border, mix(page, text, 0.1)),
        text,
        quiet: readable(quiet, text, &[frame, page, raised, popover]),
        accent: first(own.accent.or(own.blue), base.accent),
        warning: readable(first(own.warning, base.warning), text, &[page]),
        button: role(own.button, inks.blue),
        unread: role(own.unread, inks.blue),
        due: [
            role(own.due_soon, inks.red),
            role(own.due_later, inks.yellow),
        ],
        accounts: several(&own.accounts, inks.accounts()),
        initials: several(&own.initials, inks.initials()),
        inks,
    }
}

/// This colour, or as much nearer to that of the text as it takes to read it on all of these.
fn readable(color: Hsla, text: Hsla, behind: &[Hsla]) -> Hsla {
    let steps = [0., 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9];
    let clear = |color: &Hsla| behind.iter().all(|behind| contrast(*color, *behind) >= 4.5);
    let mut mixed = steps.into_iter().map(|part| mix(color, text, part));
    mixed.find(clear).unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::tests::is_readable;

    #[test]
    fn the_example_is_the_theme_that_is_built_in() {
        let text = include_str!("../../../../examples/theme.nix");
        let colors = mailstronaut_config::native::raw_data(text).expect("Nix");
        let colors: Colors = serde_json::from_value(colors).expect("a theme");
        let example = chosen(&colors, true).expect("a look");
        let all = |look: Look| {
            let surfaces = [look.frame, look.page, look.raised, look.popover, look.hover];
            let words = [
                look.border,
                look.text,
                look.quiet,
                look.accent,
                look.warning,
            ];
            let mail = [look.button, look.unread, look.due[0], look.due[1]];
            let inks = [look.accounts, look.initials, look.inks.accounts()].concat();
            let all = [&surfaces[..], &words, &mail, &inks].concat();
            let parts = |color: Hsla| {
                let color = gpui::Rgba::from(color);
                [color.r, color.g, color.b]
            };
            all.into_iter().flat_map(parts).collect::<Vec<_>>()
        };
        let (example, built_in) = (all(example), all(built_in().dark));
        assert_eq!(example.len(), built_in.len());
        for (part, (one, other)) in example.iter().zip(&built_in).enumerate() {
            // A mixed colour is rounded when it is written out.
            assert!((one - other).abs() < 2. / 255., "{part}: {one}, {other}");
        }
    }

    #[test]
    fn a_theme_changes_what_it_names() {
        let plain = built_in().dark;
        let colors = Colors {
            unread: Some(Color(0x00ff_0000)),
            ..Colors::default()
        };
        let look = chosen(&colors, true).expect("a look");
        assert_ne!(look.unread, plain.unread);
        assert!(
            look == Look {
                unread: look.unread,
                ..plain
            }
        );
    }

    #[test]
    fn the_surfaces_follow_a_page_of_ones_own_and_stay_readable() {
        for (page, text, dark) in [
            (0x0028_2c34, 0x00ab_b2bf, true),
            (0x0000_0000, 0x00ff_ffff, true),
            (0x00fd_f6e3, 0x0033_4b54, false),
        ] {
            let colors = Colors {
                page: Some(Color(page)),
                text: Some(Color(text)),
                secondary_text: Some(Color(if dark { 0x0040_4040 } else { 0x00d0_d0d0 })),
                ..Colors::default()
            };
            let look = chosen(&colors, dark).expect("a look");
            is_readable(&look);
            assert!(contrast(look.raised, look.text) < contrast(look.page, look.text));
            assert!(chosen(&colors, !dark).is_err());
        }
    }
}
