//! Small drawings for places with nothing in them. The files in `assets/scenes` have shapes and
//! no colours; a style sheet with those of the theme is put in when one is drawn.

use std::sync::Arc;

use gpui::{
    App, Asset, IntoElement, ParentElement as _, RenderImage, RenderOnce, Styled as _, Window, div,
    img, px,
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

impl Scene {
    /// What is far away, and what is near and comes to rest in front of it.
    const fn layers(self) -> [&'static str; 2] {
        macro_rules! layers {
            ($name:literal) => {
                [
                    include_str!(concat!("../../../assets/scenes/", $name, "-far.svg")),
                    include_str!(concat!("../../../assets/scenes/", $name, "-near.svg")),
                ]
            };
        }
        match self {
            Self::Drift => layers!("drift"),
            Self::Clear => layers!("clear"),
            Self::Search => layers!("search"),
            Self::Launch => layers!("launch"),
        }
    }
}

/// Both layers of a scene in the colours of a style sheet, for exactly the pixels they cover, so
/// that thin lines stay clean. This takes longer than a frame may, so GPUI does it in the
/// background, and keeps them.
struct Drawing;

impl Asset for Drawing {
    type Source = (Scene, String, u32);
    type Output = [Arc<RenderImage>; 2];

    #[expect(
        clippy::manual_async_fn,
        reason = "An async function would take the application with it, which cannot leave its thread."
    )]
    fn load(
        (scene, style, height): Self::Source,
        _: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        async move {
            scene.layers().map(|layer| {
                let pixels = draw(&coloured(layer, &style), height).unwrap_or_default();
                Arc::new(RenderImage::new([image::Frame::new(pixels)]))
            })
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
        let layer = |id: &'static str, from, picture| {
            let picture = div().size_full().child(img(picture).size_full());
            div().absolute().inset_0().child(arrive(id, from, picture))
        };
        div()
            .relative()
            .flex_none()
            .h(height)
            .w(height * 1.6)
            .children(drawn.into_iter().flat_map(|[far, near]| {
                [
                    layer("scene-far", px(0.), far),
                    layer("scene-near", px(14.), near),
                ]
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scene_can_be_drawn_in_both_themes() {
        for scene in [Scene::Drift, Scene::Clear, Scene::Search, Scene::Launch] {
            for layer in scene.layers() {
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
