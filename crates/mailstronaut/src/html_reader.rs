//! One message's page inside a scrolled conversation: as tall as the message, with bounded
//! Blitz pixels only where it is visible, and no HTML events.

use std::{rc::Rc, sync::Arc, time::Duration};

use gpui::component::{ActiveTheme as _, scroll::ScrollableElement as _};
use gpui::{
    Bounds, Context, Corners, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    KeyBinding, MouseButton, ParentElement as _, Pixels, Render, RenderImage, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Task, Window, canvas, div, point,
    prelude::FluentBuilder as _, px,
};
use mailstronaut_render::{Link, View};
use tokio::sync::watch;

use crate::html_worker::{Action, Content, Pointer, Reply, Request};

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

struct Drag {
    anchor: (f64, f64),
    moved: bool,
}

/// One finished raster and the part of the document it shows, in CSS pixels.
#[derive(Clone)]
struct Tile {
    view: View,
    origin: (f64, f64),
    image: Arc<RenderImage>,
    has_quote: bool,
}

/// How long the previous message's page may stand in for one being prepared. Most are ready
/// sooner, and an empty page in between would be seen as a flash.
const HOLD: Duration = Duration::from_millis(250);

/// The page of the message just left, where it was. It cannot be scrolled, selected or
/// followed, and showing it never counts as showing the new message.
struct Held {
    tile: Tile,
    offset: gpui::Point<Pixels>,
    extent: gpui::Size<Pixels>,
    _expiry: Task<()>,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "Each is a separate fact about the page, and any mix of them can hold."
)]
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
    // Tiles no longer painted. GPUI keeps each one's texture in the sprite atlas until it is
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
    over_link: bool,
    _responses: Task<()>,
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
        let (channels, responses) = match crate::html_worker::start(runtime) {
            Ok(crate::html_worker::Worker {
                requests,
                pointer,
                mut replies,
            }) => {
                let task = cx.spawn_in(window, async move |this, cx| {
                    while let Some(reply) = replies.recv().await {
                        if this
                            .update_in(cx, |this, window, cx| this.receive(reply, window, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                    _ = this.update_in(cx, |this, _, cx| {
                        if this.content.is_some() {
                            cx.emit(Event::Failed(this.epoch));
                        }
                    });
                });
                (Some((requests, pointer)), task)
            }
            Err(_) => (None, Task::ready(())),
        };
        let (sender, pointer) = channels.unzip();
        Self {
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
            sender,
            pointer,
            mouse: None,
            over_link: false,
            _responses: responses,
        }
    }

    pub fn show(&mut self, content: Arc<Content>, epoch: u64, cx: &mut Context<Self>) {
        self.leave(cx);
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
            Some(Held {
                tile: self.tile.take()?,
                offset: self.shown?.offset,
                extent: self.extent,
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

    fn release(&mut self) {
        if let Some(held) = self.held.take() {
            self.retired.push(held.tile.image);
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
        self.over_link = false;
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
        self.send(view, action);
        self.selected_text = text;
    }

    fn reset_selection(&mut self) {
        self.drag = None;
        self.action = Action::Paint;
        self.selected_text = None;
        self.copy_pending = false;
    }

    fn send(&mut self, view: View, action: Action) {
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
    }

    fn receive(&mut self, reply: Reply, window: &Window, cx: &mut Context<Self>) {
        let (serial, view, selected_text, result) = match reply {
            Reply::OverLink { epoch, over } => {
                if epoch == self.epoch && self.content.is_some() && over != self.over_link {
                    self.over_link = over;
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
            Ok(frame) => {
                self.links = frame.links.clone();
                self.web_images = frame.remote_images.clone();
                self.extent = gpui::size(
                    Pixels::from(frame.content_width),
                    Pixels::from(frame.content_height),
                );
                if let Some(pixels) =
                    image::RgbaImage::from_raw(frame.width, frame.height, frame.pixels)
                {
                    self.retire_tile();
                    self.release();
                    self.tile = Some(Tile {
                        view,
                        origin: (frame.origin_x, frame.origin_y),
                        image: Arc::new(RenderImage::new([image::Frame::new(pixels)])),
                        has_quote: frame.has_quote,
                    });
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
                } else {
                    cx.emit(Event::Failed(epoch));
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
        self.web_images.clone()
    }

    /// Whether the message quotes earlier mail, and whether that is unfolded.
    pub fn quote(&self) -> Option<bool> {
        self.tile.as_ref()?.has_quote.then_some(self.quote)
    }

    pub fn toggle_quote(&mut self, cx: &mut Context<Self>) {
        self.quote = !self.quote;
        cx.notify();
    }

    pub fn links(&self) -> Arc<[Link]> {
        self.links.clone()
    }

    fn retire_tile(&mut self) {
        if let Some(tile) = self.tile.take() {
            self.retired.push(tile.image);
        }
    }

    /// The document position under a window position, in the layout being shown.
    fn document_point(&self, position: gpui::Point<Pixels>) -> Option<(View, (f64, f64))> {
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
    fn point_at_mouse(&mut self, cx: &mut Context<Self>) {
        let point = self
            .mouse
            .and_then(|mouse| self.document_point(mouse))
            .map(|(_, point)| (self.epoch, point));
        if point.is_none() && self.over_link {
            self.over_link = false;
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

    fn pointer_move(&mut self, position: gpui::Point<Pixels>, released: bool) {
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
            self.send(view, action);
        }
    }

    fn copy_selection(&mut self, cx: &Context<Self>) {
        if let Some(text) = &self.selected_text {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
        } else if matches!(self.action, Action::Select { .. }) {
            self.copy_pending = true;
        }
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
            .when(self.over_link, gpui::Styled::cursor_pointer)
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                this.mouse = Some(event.position);
                if event.dragging() {
                    this.pointer_move(event.position, false);
                } else {
                    this.point_at_mouse(cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseUpEvent, _, _| {
                    this.pointer_move(event.position, true);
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
        let held = self
            .held
            .as_ref()
            .map(|held| (held.tile.clone(), held.offset));
        let announced = self.ready;
        let dark = cx.theme().mode.is_dark();
        let paper = paper(cx);
        let scale = window.scale_factor();
        let quote = self.quote;
        canvas(
            move |_, window, cx| {
                let visible = Rc::new(Visible {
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
                });
                let size = visible.shown.bounds.size;
                if size.width > px(0.) && size.height > px(0.) {
                    let (weak, visible) = (weak.clone(), visible.clone());
                    cx.defer(move |cx| {
                        _ = weak.update(cx, |this, cx| this.show_part(&visible, cx));
                    });
                }
                (visible, weak)
            },
            move |_, (visible, weak), window, cx| {
                let Some(tile) = tile else {
                    if let Some((tile, offset)) = held
                        && tile.view.dark == visible.dark
                    {
                        visible.at(offset).paint(tile, window);
                    }
                    return;
                };
                if visible.paint(tile, window) && !announced {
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

/// Rasters which differ only in where they start show one layout.
fn same_layout(a: &View, b: &View) -> bool {
    View {
        scroll_x: b.scroll_x,
        scroll_y: b.scroll_y,
        ..*a
    } == *b
}

/// The part of the window that shows the page, and where the page starts from there.
#[derive(Clone, Copy)]
struct Shown {
    bounds: Bounds<Pixels>,
    offset: gpui::Point<Pixels>,
}

impl Shown {
    fn new(page: Bounds<Pixels>, sideways: Pixels, mask: Bounds<Pixels>) -> Self {
        let bounds = page.intersect(&mask);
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
struct Visible {
    shown: Shown,
    /// The height of the whole reading area. Layout follows this, whatever part of it shows
    /// this page.
    window: Pixels,
    scale: f32,
    dark: bool,
    paper: [u8; 3],
    quote: bool,
}

impl Visible {
    const fn at(&self, offset: gpui::Point<Pixels>) -> Self {
        Self {
            shown: Shown {
                offset,
                ..self.shown
            },
            ..*self
        }
    }

    fn paint(&self, tile: Tile, window: &mut Window) -> bool {
        let place = self.place(&tile);
        window
            .paint_image(place, place, Corners::default(), tile.image, 0, false)
            .is_ok()
    }

    fn scroll(&self) -> (f64, f64) {
        (
            (-f64::from(self.shown.offset.x)).max(0.0),
            (-f64::from(self.shown.offset.y)).max(0.0),
        )
    }

    /// A raster of this width, extending above and below what is visible.
    fn tile(&self) -> Option<View> {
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
    fn surrounded_by(&self, tile: &View, extent: (f64, f64)) -> bool {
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
    fn place(&self, tile: &Tile) -> Bounds<Pixels> {
        let scale = tile.view.scale;
        let align =
            |n: f64| Pixels::from((n * f64::from(self.scale)).round() / f64::from(self.scale));
        Bounds::new(
            point(
                align(f64::from(self.shown.bounds.origin.x + self.shown.offset.x) + tile.origin.0),
                align(f64::from(self.shown.bounds.origin.y + self.shown.offset.y) + tile.origin.1),
            ),
            gpui::size(
                Pixels::from(f64::from(tile.view.width) / f64::from(scale)),
                Pixels::from(f64::from(tile.view.height) / f64::from(scale)),
            ),
        )
    }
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
mod tests {
    use super::*;

    fn visible(width: f32, height: f32, scale: f32, x: f32, y: f32) -> Visible {
        Visible {
            shown: Shown {
                bounds: Bounds::new(point(px(500.), px(200.)), gpui::size(px(width), px(height))),
                offset: point(px(x), px(y)),
            },
            window: px(height),
            scale,
            dark: true,
            paper: [10; 3],
            quote: false,
        }
    }

    #[test]
    fn a_raster_surrounds_the_window_and_stays_within_physical_bounds() {
        let view = visible(600., 400., 2.0, -30., -900.)
            .tile()
            .expect("valid native geometry");
        assert_eq!(
            (view.width, view.window_height, view.height),
            (1200, 800, 2400)
        );
        assert_eq!((view.scroll_x, view.scroll_y), (30.0, 500.0));
        assert!(view.dark);
        // Overscroll above the start cannot request a negative position.
        let top = visible(600., 400., 1.0, 4., 9.).tile().expect("clamped");
        assert_eq!((top.scroll_x, top.scroll_y), (0.0, 0.0));
        let large = visible(2000., 1300., 2.0, 0., 0.)
            .tile()
            .expect("large window");
        assert!(
            u64::from(large.width) * u64::from(large.height) <= mailstronaut_render::MAX_PIXELS
        );
        assert!(large.height >= large.window_height);
        for invalid in [
            visible(600., 400., f32::NAN, 0., 0.),
            visible(600., 400., 0.49, 0., 0.),
            visible(600., 400., 8.01, 0., 0.),
            visible(0., 400., 1.0, 0., 0.),
            visible(f32::NAN, 400., 1.0, 0., 0.),
            visible(600., f32::INFINITY, 1.0, 0., 0.),
            visible(4097., 1., 1.0, 0., 0.),
            visible(1., 4097., 1.0, 0., 0.),
            visible(600., 400., 1.0, f32::NAN, 0.),
            visible(600., 400., 1.0, 0., f32::NEG_INFINITY),
        ] {
            assert!(invalid.tile().is_none());
        }
    }

    #[test]
    fn a_page_partly_scrolled_away_asks_for_the_part_in_the_window() {
        // 3,000 pixels of page in a 400-pixel window, scrolled so that 100 of them show.
        let page = Bounds::new(point(px(20.), px(300.)), gpui::size(px(600.), px(3000.)));
        let window = Bounds::new(point(px(0.), px(0.)), gpui::size(px(700.), px(400.)));
        let shown = Shown::new(page, px(0.), window);
        assert_eq!(shown.bounds.size, gpui::size(px(600.), px(100.)));
        assert_eq!(shown.offset, point(px(0.), px(0.)));
        let up = Bounds::new(point(px(20.), px(-900.)), page.size);
        let shown = Shown::new(up, px(-30.), window);
        assert_eq!(shown.bounds.size, gpui::size(px(600.), px(400.)));
        assert_eq!(shown.offset, point(px(-30.), px(-900.)));
        let visible = Visible {
            shown,
            window: px(400.),
            ..visible(1., 1., 1.0, 0., 0.)
        };
        let view = visible.tile().expect("tile");
        assert_eq!((view.window_height, view.height), (400, 1200));
        assert!((view.scroll_y - 500.0).abs() < 0.01);
    }

    #[test]
    fn small_scrolls_reuse_the_raster_and_document_ends_never_ask_for_more() {
        let extent = (600.0, 5000.0);
        let tile = visible(600., 400., 1.0, 0., -1000.).tile().expect("tile");
        assert_eq!((tile.scroll_y, tile.height), (600.0, 1200));
        for (scroll, reused) in [
            (-1000., true),
            (-1150., true),
            (-820., true),
            (-1300., false),
            (-700., false),
        ] {
            assert_eq!(
                visible(600., 400., 1.0, 0., scroll).surrounded_by(&tile, extent),
                reused,
                "{scroll}"
            );
        }
        let end = visible(600., 400., 1.0, 0., -4600.);
        assert!(end.surrounded_by(&end.tile().expect("end"), extent));
        let short = visible(600., 400., 1.0, 0., 0.);
        assert!(short.surrounded_by(&short.tile().expect("short"), (600.0, 90.0)));
    }

    #[test]
    fn a_raster_moves_with_the_scroll_position_on_whole_pixels() {
        let tile = Tile {
            view: visible(600., 400., 2.0, 0., -900.).tile().expect("tile"),
            origin: (0.0, 500.0),
            image: Arc::new(RenderImage::new(Vec::<image::Frame>::new())),
            has_quote: false,
        };
        let place = visible(600., 400., 2.0, 0., -900.3).place(&tile);
        assert_eq!(place.origin, point(px(500.), px(-200.5)));
        assert_eq!(place.size, gpui::size(px(600.), px(1200.)));
    }
}
