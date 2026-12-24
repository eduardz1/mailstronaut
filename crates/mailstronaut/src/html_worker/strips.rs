//! A page is handed to the window in strips. The window copies a picture to the graphics card in
//! the frame that first shows it, and all of a page at once would take longer than a frame may.

use std::sync::Arc;

use gpui::RenderImage;
use mailstronaut_render::Frame;

/// Physical pixels. Strips begin at multiples of this in the page, wherever its raster does, so
/// that the next raster has the same ones.
const TALL: usize = 256;

#[derive(Clone)]
pub struct Strip {
    /// How far below the top of the page it is, in physical pixels.
    pub top: usize,
    pub image: Arc<RenderImage>,
}

/// Take the pixels out of a frame. A strip that is the same as `before` stays the same picture,
/// which the graphics card already has.
pub fn cut(frame: &mut Frame, scale: f32, before: &[Strip]) -> Vec<Strip> {
    let mut pixels = std::mem::take(&mut frame.pixels);
    // GPUI has blue first.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "A raster starts within the page, which has a bounded length."
    )]
    let mut top = (frame.origin_y * f64::from(scale)).round() as usize;
    let line = frame.width as usize * 4;
    let mut rest = pixels.as_slice();
    let mut strips = Vec::new();
    while !rest.is_empty() {
        let lines = (TALL - top % TALL).min(rest.len() / line);
        let (strip, below) = rest.split_at(lines * line);
        let same = before.iter().find(|old| {
            old.top == top
                && old.image.size(0).width.0.unsigned_abs() == frame.width
                && old.image.as_bytes(0) == Some(strip)
        });
        strips.extend(same.cloned().or_else(|| {
            let lines = u32::try_from(lines).ok()?;
            #[cfg(test)]
            crate::counts::add(crate::counts::Count::Strip);
            let strip = image::RgbaImage::from_raw(frame.width, lines, strip.to_vec())?;
            let image = Arc::new(RenderImage::new([image::Frame::new(strip)]));
            Some(Strip { top, image })
        }));
        (top, rest) = (top + lines, below);
    }
    strips
}
