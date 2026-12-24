//! A scrollbar for columns that turn like pages.

use std::{cell::Cell, rc::Rc};

use gpui::component::scroll::ScrollbarHandle;
use gpui::{Bounds, Pixels, Point, Size, point, px, size};

/// Where the scrollbar thinks it is: conversations stand for points.
#[derive(Clone, Copy, Default)]
pub struct Travel {
    pub bounds: Bounds<Pixels>,
    pub rows: usize,
    pub top: usize,
    pub last_top: usize,
    /// Where somebody dragged it to.
    pub wanted: Option<usize>,
}

#[derive(Clone, Default)]
pub struct Bar(pub Rc<Cell<Travel>>);

#[expect(
    clippy::cast_precision_loss,
    reason = "A scrollbar is some hundred points long."
)]
impl ScrollbarHandle for Bar {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.get().bounds
    }

    fn offset(&self) -> Point<Pixels> {
        let Travel { top, last_top, .. } = self.0.get();
        let way = self.content_size().width - self.viewport_bounds().size.width;
        point(way * (-(top as f32) / last_top.max(1) as f32), px(0.))
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "It is between the first conversation and the last."
    )]
    fn set_offset(&self, offset: Point<Pixels>) {
        let mut travel = self.0.get();
        let way = self.content_size().width - travel.bounds.size.width;
        let part = (-offset.x / way.max(px(1.))).clamp(0., 1.);
        travel.wanted = Some((part * travel.last_top as f32).round() as usize);
        self.0.set(travel);
    }

    fn content_size(&self) -> Size<Pixels> {
        let Travel {
            bounds,
            rows,
            last_top,
            ..
        } = self.0.get();
        let shown = rows.saturating_sub(last_top).max(1);
        size(
            bounds.size.width * (rows as f32 / shown as f32).max(1.),
            bounds.size.height,
        )
    }
}
