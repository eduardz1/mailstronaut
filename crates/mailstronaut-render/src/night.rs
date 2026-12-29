//! Adapts an email's own colours to the dark theme while it is painted.
//!
//! Few senders write a dark style, so a dark reader would otherwise show white pages. This sits
//! between Blitz and the rasterizer: light surfaces become dark ones, dark text becomes light,
//! and hue is kept. Colours which already suit a dark page are left alone, so an email with its
//! own `prefers-color-scheme: dark` rules keeps them, and so are buttons in a strong colour, with
//! the words on them. Photographs and logos are never altered.

use std::{any::Any, sync::Arc};

use anyrender::{
    AntiAliasing, BoxShadowKind, Filter, Glyph, GlyphPixelSnap, MaskMode, NonUniformRoundedRect,
    NormalizedCoord, Paint, PaintRef, PaintScene, RegisterResourceError, RenderContext, ResourceId,
};
use peniko::{
    BlendMode, Color, Fill, FontData, Gradient, StyleRef,
    color::{Oklch, Srgb},
    kurbo::{Affine, Point, Rect, Shape, Stroke, Vec2},
};

/// Surfaces at or below this lightness already suit a dark page.
const SURFACE: f32 = 0.5;
/// Text at or above this lightness is already readable on a dark page.
const INK: f32 = 0.7;
/// From this much colour on, a surface as high as a button stays as it is.
const VIVID: f32 = 0.1;
/// How high buttons are, in CSS pixels.
const BUTTON: core::ops::RangeInclusive<f64> = 24.0..=72.0;
/// Lightness of black text once adapted.
const PAPER_WHITE: f32 = 0.93;

fn adapt(color: Color, lightness: impl FnOnce(f32) -> f32, chroma: f32) -> Color {
    let [l, c, h, alpha] = color.convert::<Oklch>().components;
    let adapted = lightness(l);
    if (adapted - l).abs() < f32::EPSILON {
        return color;
    }
    peniko::color::AlphaColor::<Oklch>::new([adapted, c.min(chroma), h, alpha]).convert::<Srgb>()
}

/// `page` is the lightness of the reader's own background, which is what white becomes: an
/// email then blends into the window instead of sitting on it as a box.
fn surface(color: Color, page: f32) -> Color {
    adapt(
        color,
        |l| {
            if l <= SURFACE {
                l
            } else {
                let excess = (l.min(1.0) - SURFACE) / (1.0 - SURFACE);
                excess.mul_add(page.min(SURFACE) - SURFACE, SURFACE)
            }
        },
        0.11,
    )
}

fn ink(color: Color, _page: f32) -> Color {
    adapt(
        color,
        |l| {
            if l >= INK {
                l
            } else {
                (l.max(0.0) / INK).mul_add(INK - PAPER_WHITE, PAPER_WHITE)
            }
        },
        0.15,
    )
}

/// Rules and underlines: dark ones behave as text, light ones as part of the page.
fn line(color: Color, page: f32) -> Color {
    if color.convert::<Oklch>().components[0] < SURFACE {
        ink(color, page)
    } else {
        surface(color, page)
    }
}

fn vivid(color: Color) -> bool {
    color.components[3] > 0.5 && color.convert::<Oklch>().components[1] >= VIVID
}

/// A surface as the mail has it, and where it is in the picture.
struct Laid {
    place: Rect,
    color: Color,
    /// Whether it was painted as it is.
    kept: bool,
}

pub struct Night<'a, S> {
    scene: &'a mut S,
    scale: f64,
    /// The surfaces so far, the lowest first.
    laid: Vec<Laid>,
    /// Shapes no thicker than this many physical pixels are drawn as lines.
    line: f64,
    page: f32,
}

impl<'a, S: PaintScene> Night<'a, S> {
    pub fn new(scene: &'a mut S, scale: f64, paper: Color) -> Self {
        Self {
            scene,
            scale,
            laid: Vec::new(),
            page: paper.convert::<Oklch>().components[0],
            line: 4.0 * scale,
        }
    }

    /// The topmost surface that is behind all of a place.
    fn behind(&self, place: Rect) -> Option<&Laid> {
        let inside = |laid: &&Laid| laid.place.inflate(1.0, 1.0).contains_rect(place);
        self.laid.iter().rev().find(inside)
    }

    /// How a shape is painted, and what it is from now on for what lies on it.
    fn lay(&mut self, brush: &PaintRef<'_>, place: Rect, thin: bool) -> fn(Color, f32) -> Color {
        let Paint::Solid(color) = *brush else {
            return if thin { line } else { surface };
        };
        let below = self.behind(place);
        if thin {
            // The edge of a button belongs to it, unless it is as pale as the page was. A strip in
            // the colour of the page is no rule.
            return match below {
                Some(below) if below.kept && vivid(color) => |color, _| color,
                Some(below) if below.kept => surface,
                Some(below) if below.color == color => surface,
                _ => line,
            };
        }
        let kept = vivid(color) && BUTTON.contains(&(place.height() / self.scale));
        if color.components[3] > 0.5 {
            self.laid.push(Laid { place, color, kept });
        }
        if kept { |color, _| color } else { surface }
    }

    fn paint(
        &mut self,
        brush: PaintRef<'_>,
        map: fn(Color, f32) -> Color,
        draw: impl FnOnce(&mut S, PaintRef<'_>),
    ) {
        let (scene, page) = (&mut *self.scene, self.page);
        match brush {
            Paint::Solid(color) => draw(scene, Paint::Solid(map(color, page))),
            Paint::Gradient(gradient) => {
                let mut gradient: Gradient = gradient.clone();
                for stop in gradient.stops.iter_mut() {
                    stop.color = map(stop.color.to_alpha_color::<Srgb>(), page).into();
                }
                draw(scene, Paint::Gradient(&gradient));
            }
            other => draw(scene, other),
        }
    }
}

impl<S: PaintScene> RenderContext for Night<'_, S> {
    fn try_register_custom_resource(
        &mut self,
        resource: Box<dyn Any>,
    ) -> Result<ResourceId, RegisterResourceError> {
        self.scene.try_register_custom_resource(resource)
    }

    fn unregister_resource(&mut self, resource_id: ResourceId) {
        self.scene.unregister_resource(resource_id);
    }

    fn renderer_specific_context(&self) -> Option<Box<dyn Any>> {
        self.scene.renderer_specific_context()
    }
}

impl<S: PaintScene> PaintScene for Night<'_, S> {
    fn reset(&mut self) {
        self.scene.reset();
    }

    fn push_layer(
        &mut self,
        fill: Fill,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
        filter: Option<Arc<Filter>>,
        backdrop_filter: Option<Arc<Filter>>,
    ) {
        self.scene
            .push_layer(fill, blend, alpha, transform, clip, filter, backdrop_filter);
    }

    fn push_clip_layer(&mut self, fill: Fill, transform: Affine, clip: &impl Shape) {
        self.scene.push_clip_layer(fill, transform, clip);
    }

    fn push_mask_layer(
        &mut self,
        fill: Fill,
        mode: MaskMode,
        transform: Affine,
        clip: &impl Shape,
    ) {
        self.scene.push_mask_layer(fill, mode, transform, clip);
    }

    fn pop_layer(&mut self) {
        self.scene.pop_layer();
    }

    fn stroke<'a>(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    ) {
        let brush = brush.into();
        let place = transform.transform_rect_bbox(shape.bounding_box());
        let map = self.lay(&brush, place, true);
        self.paint(brush, map, |scene, brush| {
            scene.stroke(
                style,
                transform,
                brush,
                brush_transform,
                shape,
                anti_aliasing,
            );
        });
    }

    fn fill<'a>(
        &mut self,
        style: Fill,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    ) {
        // A rule covers little for its length; so does a frame, whose middle is empty.
        let bounds = shape.bounding_box();
        let thin = shape.area().abs() <= self.line * (bounds.width() + bounds.height());
        let brush = brush.into();
        let map = self.lay(&brush, transform.transform_rect_bbox(bounds), thin);
        self.paint(brush, map, |scene, brush| {
            scene.fill(
                style,
                transform,
                brush,
                brush_transform,
                shape,
                anti_aliasing,
            );
        });
    }

    fn draw_glyphs<'a, 's: 'a>(
        &'s mut self,
        font: &'a FontData,
        font_size: f32,
        pixel_snap: GlyphPixelSnap,
        normalized_coords: &'a [NormalizedCoord],
        embolden: Vec2,
        style: impl Into<StyleRef<'a>>,
        brush: impl Into<PaintRef<'a>>,
        brush_alpha: f32,
        transform: Affine,
        glyph_transform: Option<Affine>,
        glyphs: impl Iterator<Item = Glyph> + Clone,
        anti_aliasing: AntiAliasing,
    ) {
        let on_button = glyphs.clone().next().is_some_and(|glyph| {
            let point = transform * Point::new(glyph.x.into(), glyph.y.into());
            let below = self.behind(Rect::from_points(point, point));
            below.is_some_and(|below| below.kept)
        });
        let brush = match brush.into() {
            Paint::Solid(color) if !on_button => Paint::Solid(ink(color, self.page)),
            other => other,
        };
        self.scene.draw_glyphs(
            font,
            font_size,
            pixel_snap,
            normalized_coords,
            embolden,
            style,
            brush,
            brush_alpha,
            transform,
            glyph_transform,
            glyphs,
            anti_aliasing,
        );
    }

    fn draw_box_shadow(
        &mut self,
        transform: Affine,
        box_shape: &NonUniformRoundedRect,
        offset: Vec2,
        spread: f64,
        std_dev: f64,
        color: Color,
        kind: BoxShadowKind,
    ) {
        self.scene.draw_box_shadow(
            transform,
            box_shape,
            offset,
            spread,
            std_dev,
            surface(color, self.page),
            kind,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render;

    const PAGE: f32 = 0.145;

    fn lightness(color: Color) -> f32 {
        color.convert::<Oklch>().components[0]
    }

    fn gray(value: u8) -> Color {
        Color::from_rgb8(value, value, value)
    }

    #[test]
    fn adapted_text_stays_readable_on_every_adapted_surface_it_was_readable_on() {
        for background in 0..=255_u8 {
            for text in 0..=255_u8 {
                let (before, after) = (
                    lightness(gray(text)) - lightness(gray(background)),
                    lightness(ink(gray(text), PAGE)) - lightness(surface(gray(background), PAGE)),
                );
                // Dark text on a light page is the case dark mode has to turn around.
                if before < -0.45 {
                    assert!(after > 0.2, "text {text} on {background}: {after}");
                }
                // Light text on a dark header already suits the theme and must stay so.
                if before > 0.45 {
                    assert!(after > 0.4, "text {text} on {background}: {after}");
                }
            }
        }
    }

    #[test]
    fn colours_that_already_suit_a_dark_page_are_untouched() {
        for value in [0, 32, 80] {
            assert_eq!(surface(gray(value), PAGE), gray(value));
        }
        for value in [170, 220, 255] {
            assert_eq!(ink(gray(value), PAGE), gray(value));
        }
        let translucent = surface(Color::from_rgba8(255, 255, 255, 128), PAGE);
        assert!((translucent.components[3] - 128.0 / 255.0).abs() < 0.001);
    }

    /// The colour at a place of a page that is painted for the dark theme.
    fn dark_at(html: &str, x: usize, y: usize) -> [u8; 3] {
        let frame = render(html, 200, 100, true).expect("dark");
        let at = (y * 200 + x) * 4;
        [frame.pixels[at], frame.pixels[at + 1], frame.pixels[at + 2]]
    }

    #[test]
    fn a_button_keeps_its_colours_and_a_large_surface_does_not() {
        let button = |height: u32, color: &str| {
            format!(
                "<body style='margin:0'><div style='width:100px;height:{height}px;\
                 background:#ffd814;border:2px solid {color}'></div>"
            )
        };
        assert_eq!(dark_at(&button(32, "#fcd200"), 50, 20), [0xff, 0xd8, 0x14]);
        assert_eq!(dark_at(&button(32, "#fcd200"), 50, 0), [0xfc, 0xd2, 0]);
        assert!(dark_at(&button(90, "#fcd200"), 50, 20)[0] < 100);
        // An edge that was not seen on a white page is not seen on a dark one.
        assert!(dark_at(&button(32, "#fff"), 50, 0)[0] < 50);
        // Black words on it stay black, and those beside it become light.
        let words = |background: &str| {
            let html = format!(
                "<body style='margin:0'><div style='font:bold 40px/40px sans-serif;color:#000;\
                 {background}'>\u{2588}\u{2588}</div>"
            );
            dark_at(&html, 20, 20)
        };
        assert!(words("background:#ffd814")[0] < 50);
        assert!(words("")[0] > 200);
    }

    #[test]
    fn a_low_strip_of_a_dark_page_is_no_rule() {
        let page = |strip: &str| {
            format!(
                "<body style='margin:0;background:#191a19'><div style='height:20px'></div>\
                 <div style='height:1px;background:{strip}'></div>"
            )
        };
        assert_eq!(dark_at(&page("#191a19"), 50, 20), [0x19, 0x1a, 0x19]);
        assert!(
            dark_at(&page("#000"), 50, 20)[0] > 200,
            "a black rule is seen"
        );
    }

    #[test]
    fn an_email_without_dark_styles_becomes_dark_and_keeps_its_images() {
        let html = "<body style='margin:0;background:#ffffff;color:#000'><div style='width:80px;height:40px'></div><div style='width:80px;height:40px;background:#ffffcc'></div></body>";
        let light = render(html, 100, 100, false).expect("light");
        let dark = render(html, 100, 100, true).expect("dark");
        assert_eq!(light.pixels[..4], [255, 255, 255, 255]);
        assert!(dark.pixels[..3].iter().all(|channel| *channel < 50));
        assert_eq!(dark.pixels[3], 255);
        let tinted = &dark.pixels[(60 * 100 + 40) * 4..][..3];
        assert!(tinted.iter().all(|channel| *channel < 80), "{tinted:?}");
        assert!(tinted[0] > tinted[2], "a yellow panel stays yellow");
    }
}
