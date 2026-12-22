//! Adapts an email's own colours to the dark theme while it is painted.
//!
//! Few senders write a dark style, so a dark reader would otherwise show white pages. This sits
//! between Blitz and the rasterizer: light surfaces become dark ones, dark text becomes light,
//! and hue is kept. Colours which already suit a dark page are left alone, so an email with its
//! own `prefers-color-scheme: dark` rules keeps them. Photographs and logos are never altered.

use std::{any::Any, sync::Arc};

use anyrender::{
    AntiAliasing, BoxShadowKind, Filter, Glyph, GlyphPixelSnap, MaskMode, NonUniformRoundedRect,
    NormalizedCoord, Paint, PaintRef, PaintScene, RegisterResourceError, RenderContext, ResourceId,
};
use peniko::{
    BlendMode, Color, Fill, FontData, Gradient, StyleRef,
    color::{Oklch, Srgb},
    kurbo::{Affine, Shape, Stroke, Vec2},
};

/// Surfaces at or below this lightness already suit a dark page.
const SURFACE: f32 = 0.5;
/// Text at or above this lightness is already readable on a dark page.
const INK: f32 = 0.7;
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

pub struct Night<'a, S> {
    scene: &'a mut S,
    /// Shapes no thicker than this many physical pixels are drawn as lines.
    line: f64,
    page: f32,
}

impl<'a, S: PaintScene> Night<'a, S> {
    pub fn new(scene: &'a mut S, scale: f64, paper: Color) -> Self {
        Self {
            scene,
            page: paper.convert::<Oklch>().components[0],
            line: 4.0 * scale,
        }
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
        self.paint(brush.into(), line, |scene, brush| {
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
        let map = if shape.area().abs() <= self.line * (bounds.width() + bounds.height()) {
            line
        } else {
            surface
        };
        self.paint(brush.into(), map, |scene, brush| {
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
        let brush = match brush.into() {
            Paint::Solid(color) => Paint::Solid(ink(color, self.page)),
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
