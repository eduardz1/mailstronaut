//! One message inside a scrolled conversation: as tall as the message, drawn only where it
//! is visible.

mod pointer;
mod visible;

use std::{sync::Arc, time::Duration};

use gpui::component::{ActiveTheme as _, scroll::ScrollableElement as _};
use gpui::{
    Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement, KeyBinding,
    MouseButton, ParentElement as _, Pixels, Render, RenderImage, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Task, Window, canvas, div, point,
    prelude::FluentBuilder as _, px,
};
use mailstronaut_render::{Link, View};
use tokio::sync::watch;

use crate::html_worker::{Action, Busy, Content, Pointer, Reply, Request, Strip};
use pointer::Drag;
use visible::{Shown, Visible, same_layout};

gpui::actions!(
    html_reader,
    [
        #[derive(Eq)]
        /// Scroll the HTML viewport by one page.
        PageDown,
        #[derive(Eq)]
        /// Scroll the HTML viewport back one page.
        PageUp,
        #[derive(Eq)]
        /// Scroll to the top of the HTML document.
        DocumentHome,
        #[derive(Eq)]
        /// Scroll to the bottom of the HTML document.
        DocumentEnd,
        #[derive(Eq)]
        /// Copy the highlighted HTML text.
        CopySelection
    ]
);

pub enum Event {
    Ready(u64),
    Failed(u64),
    Link(u64, Link),
}

/// One finished raster and the part of the document it shows, in CSS pixels.
#[derive(Clone)]
struct Tile {
    view: View,
    origin: (f64, f64),
    strips: Arc<[Strip]>,
    has_quote: bool,
}

/// How long the previous message's page may stand in for one being prepared. Most are ready
/// sooner, and an empty page in between would be seen as a flash.
const HOLD: Duration = Duration::from_millis(250);

/// How long a page may take before the message is shown as plain text instead.
const PATIENCE: Duration = Duration::from_secs(8);
/// A worker that has been at the message before for this long is not waited for.
const BUSY: Duration = Duration::from_secs(1);

/// The page of the message just left. It cannot be selected or followed, and showing it never
/// counts as showing the new message.
struct Held {
    tile: Tile,
    extent: gpui::Size<Pixels>,
    quote: Option<bool>,
    links: Arc<[Link]>,
    web_images: Arc<[String]>,
    _expiry: Task<()>,
}

pub struct HtmlReader {
    focus: FocusHandle,
    /// The conversation's own scroll position, which this page is a part of.
    page: ScrollHandle,
    /// Sideways, for a message wider than the window.
    scroll: ScrollHandle,
    /// Where the page last was in the window.
    shown: Option<Shown>,
    /// Whether earlier mail quoted below this message is unfolded.
    quote: bool,
    extent: gpui::Size<Pixels>,
    content: Option<Arc<Content>>,
    translation: Option<Arc<Vec<Vec<String>>>>,
    epoch: u64,
    serial: u64,
    requested: Option<View>,
    // Stays on screen, moved by the scroll position, until a newer raster replaces it.
    tile: Option<Tile>,
    held: Option<Held>,
    // Strips no longer painted. GPUI keeps each one's texture in the sprite atlas until it is
    // dropped with a window, so `render` releases them rather than letting every switch grow it.
    retired: Vec<Arc<RenderImage>>,
    ready: bool,
    links: Arc<[Link]>,
    web_images: Arc<[String]>,
    drag: Option<Drag>,
    action: Action,
    selected_text: Option<String>,
    copy_pending: bool,
    sender: Option<watch::Sender<Option<Request>>>,
    pointer: Option<watch::Sender<Pointer>>,
    /// Where the pointer last was in the window, to look again when the page moves under it.
    mouse: Option<gpui::Point<Pixels>>,
    over_link: Option<Link>,
    runtime: tokio::runtime::Handle,
    window: gpui::AnyWindowHandle,
    busy: Busy,
    responses: Task<()>,
    patience: Task<()>,
}
impl EventEmitter<Event> for HtmlReader {}

impl HtmlReader {
    pub fn new(
        runtime: &tokio::runtime::Handle,
        page: ScrollHandle,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.bind_keys([
            KeyBinding::new("pagedown", PageDown, Some("MailHtml")),
            KeyBinding::new("pageup", PageUp, Some("MailHtml")),
            KeyBinding::new("home", DocumentHome, Some("MailHtml")),
            KeyBinding::new("end", DocumentEnd, Some("MailHtml")),
            KeyBinding::new("ctrl-c", CopySelection, Some("MailHtml")),
        ]);
        let mut reader = Self {
            focus: cx.focus_handle(),
            page,
            scroll: ScrollHandle::new(),
            shown: None,
            quote: false,
            extent: gpui::size(px(1.), px(1.)),
            content: None,
            translation: None,
            epoch: 0,
            serial: 0,
            requested: None,
            tile: None,
            held: None,
            retired: Vec::new(),
            ready: false,
            links: Arc::default(),
            web_images: Arc::default(),
            drag: None,
            action: Action::Paint,
            selected_text: None,
            copy_pending: false,
            sender: None,
            pointer: None,
            mouse: None,
            over_link: None,
            runtime: runtime.clone(),
            window: window.window_handle(),
            busy: Busy::default(),
            responses: Task::ready(()),
            patience: Task::ready(()),
        };
        reader.start_worker(cx);
        reader
    }

    /// Have the pages drawn by a new worker. One that is still busy ends when it is done.
    fn start_worker(&mut self, cx: &Context<Self>) {
        (self.sender, self.pointer) = (None, None);
        let Ok(crate::html_worker::Worker {
            requests,
            pointer,
            mut replies,
            busy,
        }) = crate::html_worker::start(&self.runtime)
        else {
            return;
        };
        (self.sender, self.pointer, self.busy) = (Some(requests), Some(pointer), busy);
        let window = self.window;
        self.responses = cx.spawn(async move |this, cx| {
            while let Some(reply) = replies.recv().await {
                let received = window.update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| this.receive(reply, window, cx))
                });
                if !matches!(received, Ok(Ok(()))) {
                    break;
                }
            }
            _ = this.update(cx, |this, cx| {
                if this.content.is_some() {
                    cx.emit(Event::Failed(this.epoch));
                }
            });
        });
    }

    /// What a click where the pointer rests would open.
    pub const fn pointed(&self) -> Option<&Link> {
        self.over_link.as_ref()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    pub fn show(&mut self, content: Arc<Content>, epoch: u64, cx: &mut Context<Self>) {
        self.leave(cx);
        if self.sender.is_none() || self.busy.longer_than(BUSY) {
            // With the message before, which nobody waits for any more.
            self.start_worker(cx);
        }
        self.content = Some(content);
        self.epoch = epoch;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.quote = false;
        if self.sender.is_none() {
            cx.emit(Event::Failed(epoch));
        }
        cx.notify();
    }

    /// Stop showing this message because another is about to take its place.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        let held = self.held.take().or_else(|| {
            let quote = self.quote();
            Some(Held {
                tile: self.tile.take()?,
                extent: self.extent,
                quote,
                links: self.links.clone(),
                web_images: self.web_images.clone(),
                _expiry: cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(HOLD).await;
                    _ = this.update(cx, |this, cx| {
                        this.release();
                        cx.notify();
                    });
                }),
            })
        });
        self.hide(cx);
        self.held = held;
    }

    /// Whether the page on the screen is that of the message before.
    pub const fn holding(&self) -> bool {
        self.held.is_some()
    }

    /// Whether there is a page to be seen, of this message or the one before.
    pub const fn drawn(&self) -> bool {
        self.tile.is_some() || self.held.is_some()
    }

    fn release(&mut self) {
        if let Some(held) = self.held.take() {
            self.retire(&held.tile);
        }
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.serial = self.serial.wrapping_add(1);
        self.content = None;
        self.translation = None;
        self.requested = None;
        self.reset_selection();
        self.retire_tile();
        self.release();
        self.links = Arc::default();
        self.web_images = Arc::default();
        self.extent = gpui::size(px(1.), px(1.));
        self.ready = false;
        self.over_link = None;
        if let Some(sender) = &self.sender {
            sender.send_replace(None);
        }
        cx.notify();
    }

    /// Ask for another raster when the current one no longer surrounds the visible part.
    fn show_part(&mut self, visible: &Visible, cx: &mut Context<Self>) {
        self.shown = Some(visible.shown);
        if self.content.is_none() {
            return;
        }
        self.point_at_mouse(cx);
        let Some(view) = visible.tile() else {
            cx.emit(Event::Failed(self.epoch));
            return;
        };
        if let Some(requested) = &self.requested {
            let known = self.tile.is_some();
            let extent = (f64::from(self.extent.width), f64::from(self.extent.height));
            if same_layout(requested, &view) && (!known || visible.surrounded_by(requested, extent))
            {
                return;
            }
            if !same_layout(requested, &view) {
                // Positions in the old layout mean nothing in the new one.
                self.reset_selection();
            }
        }
        self.requested = Some(view);
        let action = match self.action {
            Action::Select { .. } => self.action,
            Action::Paint | Action::Link { .. } => Action::Paint,
        };
        let text = self.selected_text.take();
        self.send(view, action, cx);
        self.selected_text = text;
    }

    fn send(&mut self, view: View, action: Action, cx: &Context<Self>) {
        let (Some(sender), Some(content)) = (&self.sender, &self.content) else {
            return;
        };
        self.serial = self.serial.wrapping_add(1);
        self.action = action;
        self.selected_text = None;
        self.copy_pending = false;
        sender.send_replace(Some(Request {
            serial: self.serial,
            epoch: self.epoch,
            content: content.clone(),
            translation: self.translation.clone(),
            view,
            action,
        }));
        self.patience = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            _ = this.update(cx, |this, cx| {
                if this.busy.longer_than(PATIENCE / 2) && this.content.is_some() {
                    this.start_worker(cx);
                    cx.emit(Event::Failed(this.epoch));
                }
            });
        });
    }

    fn receive(&mut self, reply: Reply, window: &Window, cx: &mut Context<Self>) {
        let (serial, view, selected_text, result) = match reply {
            Reply::OverLink { epoch, link } => {
                if epoch == self.epoch && self.content.is_some() && link != self.over_link {
                    self.over_link = link;
                    cx.notify();
                }
                return;
            }
            Reply::Link {
                serial,
                epoch,
                link,
            } => {
                if serial == self.serial
                    && epoch == self.epoch
                    && self.content.is_some()
                    && let Some(link) = link
                {
                    cx.emit(Event::Link(epoch, link));
                }
                return;
            }
            Reply::Painted {
                serial,
                epoch,
                view,
                selected_text,
                result,
            } if epoch == self.epoch && self.content.is_some() => {
                (serial, view, selected_text, result)
            }
            Reply::Painted { .. } | Reply::Retired => return,
        };
        let epoch = self.epoch;
        match result {
            Ok((frame, strips)) => {
                self.links = frame.links.clone();
                self.web_images = frame.remote_images.clone();
                self.extent = gpui::size(
                    Pixels::from(frame.content_width),
                    Pixels::from(frame.content_height),
                );
                let before = self.tile.replace(Tile {
                    view,
                    origin: (frame.origin_x, frame.origin_y),
                    strips: strips.into(),
                    has_quote: frame.has_quote,
                });
                if let Some(before) = before {
                    self.retire(&before);
                }
                self.release();
                if serial == self.serial {
                    self.selected_text = selected_text;
                    if matches!(self.action, Action::Link { .. }) {
                        self.action = Action::Paint;
                    }
                    if std::mem::take(&mut self.copy_pending)
                        && self.focus.is_focused(window)
                        && let Some(text) = &self.selected_text
                    {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
                    }
                }
            }
            Err(()) => cx.emit(Event::Failed(epoch)),
        }
        cx.notify();
    }

    /// The same message with more to show. What is on screen stays there until then.
    pub fn complete(&mut self, content: Arc<Content>, cx: &mut Context<Self>) {
        self.content = Some(content);
        self.reset_selection();
        self.requested = None;
        cx.notify();
    }

    /// The same page with these texts in its first passages, or as the sender wrote it.
    pub fn translate(&mut self, texts: Option<Arc<Vec<Vec<String>>>>, cx: &mut Context<Self>) {
        self.translation = texts;
        self.reset_selection();
        self.requested = None;
        cx.notify();
    }

    /// Addresses of images on the web that this message shows and that were left out.
    pub fn web_images(&self) -> Arc<[String]> {
        let held = self.held.as_ref().map(|held| &held.web_images);
        held.unwrap_or(&self.web_images).clone()
    }

    /// Whether the message quotes earlier mail, and whether that is unfolded.
    pub fn quote(&self) -> Option<bool> {
        if let Some(held) = &self.held {
            return held.quote;
        }
        self.tile.as_ref()?.has_quote.then_some(self.quote)
    }

    pub fn toggle_quote(&mut self, cx: &mut Context<Self>) {
        self.quote = !self.quote;
        cx.notify();
    }

    pub fn links(&self) -> Arc<[Link]> {
        let held = self.held.as_ref().map(|held| &held.links);
        held.unwrap_or(&self.links).clone()
    }

    fn retire_tile(&mut self) {
        if let Some(tile) = self.tile.take() {
            self.retire(&tile);
        }
    }

    /// Let go of what a tile shows and the one on the screen does not.
    fn retire(&mut self, tile: &Tile) {
        let kept = self.tile.as_ref().map_or(&[][..], |tile| &tile.strips);
        let gone = tile.strips.iter().filter(|gone| {
            let same = |kept: &Strip| Arc::ptr_eq(&kept.image, &gone.image);
            !kept.iter().any(same)
        });
        self.retired.extend(gone.map(|strip| strip.image.clone()));
    }

    fn scroll_page(&self, direction: f32, cx: &mut Context<Self>) {
        let offset = self.page.offset();
        self.page.set_offset(point(
            offset.x,
            (offset.y - self.page.bounds().size.height * (0.8 * direction))
                .clamp(-self.page.max_offset().y, px(0.)),
        ));
        cx.notify();
    }

    fn surface(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let extent = self.held.as_ref().map_or(self.extent, |held| held.extent);
        // A few lines are always asked for, or a message below the fold would never load.
        let height = extent.height.max(px(48.));
        let wide = extent.width > self.scroll.bounds().size.width + px(1.);
        div()
            .id("html-viewport")
            .relative()
            .w_full()
            .h(height)
            .overflow_x_hidden()
            .when(wide, |view| {
                view.overflow_x_scroll().restrict_scroll_to_axis()
            })
            .track_scroll(&self.scroll)
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.copy_pending = false;
                    this.drag = this.document_point(event.position).map(|(_, anchor)| Drag {
                        anchor,
                        moved: false,
                    });
                }),
            )
            .when(self.over_link.is_some(), gpui::Styled::cursor_pointer)
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                this.mouse = Some(event.position);
                if event.dragging() {
                    this.pointer_move(event.position, false, cx);
                } else {
                    this.point_at_mouse(cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseUpEvent, _, cx| {
                    this.pointer_move(event.position, true, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag = None),
            )
            .child(div().flex_none().w(extent.width).h(height))
            .child(self.raster(window, cx).absolute().inset_0().size_full())
            .horizontal_scrollbar(&self.scroll)
    }

    /// Paints the finished part of the page, and asks for more when it no longer covers what
    /// the window shows.
    fn raster(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + gpui::Styled + use<> {
        let (page, scroll) = (self.page.clone(), self.scroll.clone());
        let weak = cx.entity().downgrade();
        let tile = self.tile.clone();
        let held = self.held.as_ref().map(|held| held.tile.clone());
        let announced = self.ready;
        let dark = cx.theme().mode.is_dark();
        let paper = paper(cx);
        let scale = window.scale_factor();
        let quote = self.quote;
        let waiting = self.held.is_some();
        // Inside the line around the sheet that it lies on.
        let corner = cx.theme().radius_lg - px(1.);
        canvas(
            move |_, window, cx| {
                let visible = Visible {
                    shown: Shown::new(
                        scroll.bounds(),
                        scroll.offset().x,
                        window.content_mask().bounds,
                    ),
                    window: page.bounds().size.height,
                    scale,
                    dark,
                    paper,
                    quote,
                };
                let size = visible.shown.bounds.size;
                if size.width > px(0.) && size.height > px(0.) {
                    // The next message starts at its top, wherever the one before is.
                    let wanted = if waiting { visible.at_top() } else { visible };
                    let weak = weak.clone();
                    cx.defer(move |cx| {
                        _ = weak.update(cx, |this, cx| this.show_part(&wanted, cx));
                    });
                }
                (visible, weak)
            },
            move |_, (visible, weak), window, cx| {
                let Some(tile) = tile else {
                    if let Some(tile) = held
                        && tile.view.dark == visible.dark
                    {
                        visible.paint(&tile, corner, window);
                    }
                    return;
                };
                if visible.paint(&tile, corner, window) && !announced {
                    cx.defer(move |cx| {
                        _ = weak.update(cx, |this, cx| {
                            if this.content.is_some() && !this.ready {
                                this.ready = true;
                                cx.emit(Event::Ready(this.epoch));
                            }
                        });
                    });
                }
            },
        )
    }
}

/// The reader's own background, which an email without one is painted on.
fn paper(cx: &gpui::App) -> [u8; 3] {
    let color = gpui::Rgba::from(cx.theme().background);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "A clamped unit channel is scaled to one byte."
    )]
    [color.r, color.g, color.b].map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8)
}

impl Render for HtmlReader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for image in self.retired.drain(..) {
            cx.drop_image(image, Some(window));
        }
        div()
            .w_full()
            .key_context("MailHtml")
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.scroll_page(1.0, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.scroll_page(-1.0, cx)))
            .on_action(cx.listener(|this, _: &DocumentHome, _, cx| {
                this.page.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DocumentEnd, _, cx| {
                this.page.set_offset(-this.page.max_offset());
                cx.notify();
            }))
            .child(self.surface(window, cx))
    }
}

#[cfg(test)]
mod tests;
