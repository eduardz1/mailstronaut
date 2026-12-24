//! What part of a page the window shows, and the raster that covers it.

use gpui::{Bounds, Corners, Pixels, Window, point, px};
use mailstronaut_render::View;

use super::Tile;

/// Rasters which differ only in where they start show one layout.
pub(super) fn same_layout(a: &View, b: &View) -> bool {
    View {
        scroll_x: b.scroll_x,
        scroll_y: b.scroll_y,
        ..*a
    } == *b
}

/// The part of the window that shows the page, and where the page starts from there.
#[derive(Clone, Copy)]
pub(super) struct Shown {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) offset: gpui::Point<Pixels>,
}

impl Shown {
    pub(super) fn new(page: Bounds<Pixels>, sideways: Pixels, mask: Bounds<Pixels>) -> Self {
        // A pane on its way in from the side is cut off there. That does not make it narrower.
        let bounds = page.intersect(&Bounds::new(
            point(page.origin.x, mask.origin.y),
            gpui::size(page.size.width, mask.size.height),
        ));
        Self {
            bounds,
            offset: point(
                page.origin.x + sideways - bounds.origin.x,
                page.origin.y - bounds.origin.y,
            ),
        }
    }
}

/// What a raster has to cover, and how.
#[derive(Clone, Copy)]
pub(super) struct Visible {
    pub(super) shown: Shown,
    /// The height of the whole reading area. Layout follows this, whatever part of it shows
    /// this page.
    pub(super) window: Pixels,
    pub(super) scale: f32,
    pub(super) dark: bool,
    pub(super) paper: [u8; 3],
    pub(super) quote: bool,
}

impl Visible {
    /// As much of a page, from where it begins.
    pub(super) fn at_top(&self) -> Self {
        Self {
            shown: Shown {
                bounds: Bounds {
                    size: gpui::size(self.shown.bounds.size.width, self.window),
                    ..self.shown.bounds
                },
                offset: gpui::Point::default(),
            },
            ..*self
        }
    }

    /// Paint the strips that are seen. The others wait until they are, as painting one copies it
    /// to the graphics card.
    pub(super) fn paint(&self, tile: &Tile, corner: Pixels, window: &mut Window) -> bool {
        let place = self.place(tile);
        let first = tile.strips.first().map_or(0, |strip| strip.top);
        let seen = window.content_mask().bounds;
        tile.strips.iter().all(|strip| {
            let size = strip.image.size(0).to_pixels(tile.view.scale);
            let below = gpui::size(gpui::DevicePixels(0), (strip.top - first).into());
            let below = below.to_pixels(tile.view.scale).height;
            let place = Bounds::new(place + point(px(0.), below), size);
            if !place.intersects(&seen) {
                return true;
            }
            // A page begins where the sheet under it does, or below other parts of the message.
            let corners = if strip.top == 0 {
                Corners {
                    top_left: corner,
                    top_right: corner,
                    ..Corners::default()
                }
            } else {
                Corners::default()
            };
            window
                .paint_image(place, place, corners, strip.image.clone(), 0, false)
                .is_ok()
        })
    }

    pub(super) fn scroll(&self) -> (f64, f64) {
        (
            (-f64::from(self.shown.offset.x)).max(0.0),
            (-f64::from(self.shown.offset.y)).max(0.0),
        )
    }

    /// A raster of this width, extending above and below what is visible.
    pub(super) fn tile(&self) -> Option<View> {
        let scale = self.scale;
        if !scale.is_finite() || !(0.5..=8.0).contains(&scale) {
            return None;
        }
        let size = gpui::size(self.shown.bounds.size.width, self.window);
        let offset = self.shown.offset;
        let limit = f64::from(mailstronaut_render::MAX_SIDE);
        if ![offset.x, offset.y]
            .into_iter()
            .all(|n| f64::from(n).is_finite())
            || ![size.width, size.height].into_iter().all(|n| {
                let physical = f64::from(n) * f64::from(scale);
                physical.is_finite() && physical > 0.0 && physical <= limit
            })
        {
            return None;
        }
        let physical = size.to_device_pixels(scale);
        let width = u32::try_from(physical.width.0).ok().filter(|n| *n > 0)?;
        let window_height = u32::try_from(physical.height.0).ok().filter(|n| *n > 0)?;
        let affordable = u32::try_from(mailstronaut_render::MAX_PIXELS / u64::from(width)).ok()?;
        let height = (window_height * 3)
            .min(mailstronaut_render::MAX_SIDE)
            .min(affordable);
        if height < window_height {
            return None;
        }
        let (scroll_x, scroll_y) = self.scroll();
        // Centred on what is visible, which can be less than the whole window.
        let seen = f64::from(self.shown.bounds.size.height).min(f64::from(size.height));
        let above = (f64::from(height) / f64::from(scale) - seen) / 2.0;
        Some(View {
            width,
            height,
            window_height,
            scale,
            dark: self.dark,
            paper: self.paper,
            quote: self.quote,
            scroll_x,
            scroll_y: (scroll_y - above).max(0.0),
        })
    }

    /// Whether a raster leaves room to keep scrolling in both directions.
    pub(super) fn surrounded_by(&self, tile: &View, extent: (f64, f64)) -> bool {
        let scale = f64::from(tile.scale);
        let covers = |scroll: f64, window: f64, start: f64, length: f64, extent: f64, room: f64| {
            let start = start.min((extent - length).max(0.0));
            let scroll = scroll.min((extent - window).max(0.0));
            (start <= 0.0 || start <= scroll - room)
                && (start + length >= extent || start + length >= scroll + window + room)
        };
        let (x, y) = self.scroll();
        let (width, height) = (
            f64::from(self.shown.bounds.size.width),
            f64::from(self.shown.bounds.size.height),
        );
        // Half a pixel absorbs the rounding between logical and physical sizes.
        covers(
            x,
            width - 0.5,
            tile.scroll_x,
            f64::from(tile.width) / scale,
            extent.0,
            0.0,
        ) && covers(
            y,
            height - 0.5,
            tile.scroll_y,
            f64::from(tile.height) / scale,
            extent.1,
            (f64::from(tile.height - tile.window_height) / scale / 4.0).max(0.0),
        )
    }

    /// Where a raster belongs in the window, aligned to whole physical pixels.
    pub(super) fn place(&self, tile: &Tile) -> gpui::Point<Pixels> {
        let align =
            |n: f64| Pixels::from((n * f64::from(self.scale)).round() / f64::from(self.scale));
        point(
            align(f64::from(self.shown.bounds.origin.x + self.shown.offset.x) + tile.origin.0),
            align(f64::from(self.shown.bounds.origin.y + self.shown.offset.y) + tile.origin.1),
        )
    }
}
