//! Small drawings for places with nothing in them. The files in `assets/scenes` have shapes and
//! no colours; a style sheet with those of the theme is put in when one is drawn.

use std::{f32::consts::TAU, sync::Arc, time::Duration};

use gpui::{
    Animation, AnimationExt as _, App, Asset, Div, IntoElement, ParentElement as _, Pixels,
    RenderImage, RenderOnce, Styled as _, Window, div, img, px,
};

use resvg::{tiny_skia, usvg};

use crate::motion::arrive;

#[derive(Clone, Copy, Eq, Hash, PartialEq, IntoElement)]
pub enum Scene {
    /// No draft is open: a letter floats by.
    Drift,
    /// All is dealt with.
    Clear,
    /// A search found nothing.
    Search,
    /// There is no account yet, or its mail is on the way.
    Launch,
}

/// What a part of a drawing does while something is waited for.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Part {
    /// It is far away and stays where it is.
    Far,
    /// It is near, comes to rest in front of the others, and floats up and down.
    Near,
    /// The stars fly past.
    Stars,
    /// What comes out of the rocket flickers.
    Flame,
}

impl Scene {
    /// From the farthest to the nearest.
    const fn layers(self) -> &'static [(Part, &'static str)] {
        macro_rules! layers {
            ($($part:ident $name:literal),+) => {
                &[$((Part::$part, include_str!(concat!("../../../assets/scenes/", $name, ".svg")))),+]
            };
        }
        match self {
            Self::Drift => layers!(Far "drift-far", Near "drift-near"),
            Self::Clear => layers!(Far "clear-far", Near "clear-near"),
            Self::Search => layers!(Far "search-far", Near "search-near"),
            Self::Launch => layers!(
                Stars "launch-stars", Far "launch-far", Flame "launch-flame", Near "launch-near"
            ),
        }
    }
}

/// The layers of a scene in the colours of a style sheet, for exactly the pixels they cover, so
/// that thin lines stay clean. This takes longer than a frame may, so GPUI does it in the
/// background, and keeps them.
struct Drawing;

impl Asset for Drawing {
    type Source = (Scene, String, u32);
    type Output = Vec<(Part, Arc<RenderImage>)>;

    #[expect(
        clippy::manual_async_fn,
        reason = "An async function would take the application with it, which cannot leave its thread."
    )]
    fn load(
        (scene, style, height): Self::Source,
        _: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        async move {
            let layers = scene.layers().iter();
            let drawn = layers.map(|(part, layer)| {
                let pixels = draw(&coloured(layer, &style), height).unwrap_or_default();
                let picture = RenderImage::new([image::Frame::new(pixels)]);
                (*part, Arc::new(picture))
            });
            drawn.collect()
        }
    }
}

/// GPUI wants blue first, and colours that are not yet mixed with what is behind them.
fn draw(drawing: &str, height: u32) -> Option<image::RgbaImage> {
    let tree = usvg::Tree::from_str(drawing, &usvg::Options::default()).ok()?;
    let mut pixels = tiny_skia::Pixmap::new(height * 8 / 5, height)?;
    let scale = f32::from(u16::try_from(height).ok()?) / tree.size().height();
    let scale = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, scale, &mut pixels.as_mut());
    let bytes = pixels.pixels().iter().flat_map(|pixel| {
        let pixel = pixel.demultiply();
        [pixel.blue(), pixel.green(), pixel.red(), pixel.alpha()]
    });
    image::RgbaImage::from_raw(pixels.width(), pixels.height(), bytes.collect())
}

fn coloured(drawing: &str, style: &str) -> String {
    drawing.replacen("<defs/>", &format!("<style>{style}</style>"), 1)
}

impl RenderOnce for Scene {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.picture(false, window, cx)
    }
}

/// A scene that moves for as long as something is waited for.
#[derive(IntoElement)]
pub struct Waiting(pub Scene);

impl RenderOnce for Waiting {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.0.picture(true, window, cx)
    }
}

/// How long it takes the stars to come round.
const ROUND: Duration = Duration::from_secs(9);

impl Scene {
    fn picture(self, waiting: bool, window: &mut Window, cx: &mut App) -> Div {
        // In a low window the words matter more. A few sizes are enough.
        let room = window.viewport_size().height * 0.22;
        let height = ((room / px(20.)).round() * px(20.)).clamp(px(80.), px(200.));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "A few hundred pixels."
        )]
        let pixels = (height.as_f32() * window.scale_factor()).round() as u32;
        let drawn = window.use_asset::<Drawing>(&(self, crate::look::scene(cx), pixels), cx);
        let frame = div().relative().flex_none().h(height).w(height * 1.6);
        let Some(layers) = drawn else {
            return frame;
        };
        let all = div().size_full().relative().overflow_hidden();
        frame.child(if waiting {
            // One clock for all of it, so that each step is drawn once.
            let round = Animation::new(ROUND).repeat().with_max_fps(120.);
            all.with_animation("scene", round, move |all, at| {
                all.children(layers.iter().flat_map(|layer| layer_at(layer, at, height)))
            })
            .into_any_element()
        } else {
            all.children(layers.into_iter().map(|(part, picture)| {
                let from = if part == Part::Far { 0. } else { 14. };
                let place = div().absolute().inset_0();
                let id = ("scene", self as usize * 4 + part as usize);
                place.child(arrive(id, px(from), whole(picture)))
            }))
            .into_any_element()
        })
    }
}

fn whole(picture: Arc<RenderImage>) -> Div {
    div().size_full().child(img(picture).size_full())
}

/// A layer at a moment of the round, which ends as it began. The stars are there twice, one above
/// the other.
fn layer_at(
    (part, picture): &(Part, Arc<RenderImage>),
    at: f32,
    height: Pixels,
) -> impl Iterator<Item = Div> + use<> {
    let wave = |times: f32| (at * times * TAU).sin();
    let floating = height * 0.03 * wave(3.);
    let (top, opacity) = match part {
        Part::Far => (px(0.), 1.),
        Part::Near => (floating, 1.),
        Part::Stars => (height * at, 1.),
        Part::Flame => (
            floating + height * 0.012 * (wave(19.) - 1.),
            0.15f32.mul_add(wave(31.), 0.85),
        ),
    };
    let above = (*part == Part::Stars).then(|| top - height);
    let picture = picture.clone();
    core::iter::once(top).chain(above).map(move |top| {
        let place = div().absolute().left_0().size_full().top(top);
        place.opacity(opacity).child(whole(picture.clone()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scene_can_be_drawn_in_both_themes() {
        for scene in [Scene::Drift, Scene::Clear, Scene::Search, Scene::Launch] {
            for (_, layer) in scene.layers() {
                for style in crate::look::scenes() {
                    let picture = draw(&coloured(layer, &style), 80).expect("a drawing");
                    assert_eq!(picture.dimensions(), (128, 80));
                    let coloured = |pixel: &image::Rgba<u8>| pixel[3] > 0 && pixel[0] > 0;
                    assert!(picture.pixels().any(coloured));
                }
            }
        }
    }
}
