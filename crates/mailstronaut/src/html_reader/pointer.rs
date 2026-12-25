//! Selecting text and following links with the pointer.

use gpui::{Context, Pixels};
use mailstronaut_render::View;

use super::{HtmlReader, visible::same_layout};
use crate::html_worker::Action;

pub(super) struct Drag {
    pub(super) anchor: (f64, f64),
    pub(super) moved: bool,
}

impl HtmlReader {
    pub(super) fn reset_selection(&mut self) {
        self.drag = None;
        self.action = Action::Paint;
        self.selected_text = None;
        self.copy_pending = false;
    }

    /// The document position under a window position, in the layout being shown.
    pub(super) fn document_point(
        &self,
        position: gpui::Point<Pixels>,
    ) -> Option<(View, (f64, f64))> {
        let requested = self.requested?;
        let shown = self.shown?;
        if !same_layout(&self.tile.as_ref()?.view, &requested) || !shown.bounds.contains(&position)
        {
            return None;
        }
        let position = position - shown.bounds.origin - shown.offset;
        Some((
            requested,
            (
                f64::from(position.x).max(0.0),
                f64::from(position.y).max(0.0),
            ),
        ))
    }

    /// Ask what is under the pointer, unless that was already asked.
    pub(super) fn point_at_mouse(&mut self, cx: &mut Context<Self>) {
        let point = self
            .mouse
            .and_then(|mouse| self.document_point(mouse))
            .map(|(_, point)| (self.epoch, point));
        if point.is_none() && self.over_link.take().is_some() {
            cx.notify();
        }
        if let Some(pointer) = &self.pointer {
            pointer.send_if_modified(|last| {
                let changed = *last != point;
                *last = point;
                changed
            });
        }
    }

    pub(super) fn pointer_move(
        &mut self,
        position: gpui::Point<Pixels>,
        released: bool,
        cx: &Context<Self>,
    ) {
        let Some((view, focus)) = self.document_point(position) else {
            if released {
                self.drag = None;
            }
            return;
        };
        let Some(drag) = &mut self.drag else { return };
        let anchor = drag.anchor;
        drag.moved |= (anchor.0 - focus.0).hypot(anchor.1 - focus.1) >= 4.;
        let action = if drag.moved {
            Some(Action::Select { anchor, focus })
        } else {
            // A coalesced worker request may already have cleared its DOM while the
            // displayed frame still has a highlight. Repaint after the click in either case.
            released.then_some(Action::Link {
                point: focus,
                clear_highlight: matches!(
                    self.action,
                    Action::Select { .. }
                        | Action::Link {
                            clear_highlight: true,
                            ..
                        }
                ),
            })
        };
        if released {
            self.drag = None;
        }
        if let Some(action) = action
            && (action != self.action || matches!(action, Action::Link { .. }))
        {
            self.send(view, action, cx);
        }
    }

    pub(super) fn copy_selection(&mut self, cx: &Context<Self>) {
        if let Some(text) = &self.selected_text {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
        } else if matches!(self.action, Action::Select { .. }) {
            self.copy_pending = true;
        }
    }
}
