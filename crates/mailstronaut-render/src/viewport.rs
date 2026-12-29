//! A message laid out as a page, of which only the visible part is drawn.

use anyrender::{AntiAliasing, ImageRenderer as _, PaintScene as _};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocumentConfig, UserAgentStylesheet};
use blitz_html::DocumentHtmlParser;
use blitz_traits::{
    navigation::DummyNavigationProvider,
    shell::{ColorScheme, DummyShellProvider, Viewport},
};

use super::{
    DenyResources, Error, Frame, InlineImage, Link, MAX_DEPTH, MAX_HTML_BYTES, MAX_INLINE_IMAGES,
    MAX_LINKS, MAX_NODES, MAX_PIXELS, MAX_SIDE, RemoteImage, backdrops, fonts,
    night::Night,
    passages::{self, Passage},
    quotes::{self, Quote},
    resources, sanitize,
    tables::{self, Shown},
};
use peniko::{
    Color, Fill,
    kurbo::{Affine, Rect},
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use style::values::computed::{BorderStyle, OutlineStyle};

/// The pixels of dotted and dashed lines that a page can have.
const MOST_DOTTED: f32 = 400_000.0;
const MAX_DOCUMENT_SIDE: f64 = 1_000_000.0;

/// How long the dotted and dashed lines around a box are.
fn dotted(node: &blitz_dom::Node) -> f32 {
    let Some(style) = node.primary_styles() else {
        return 0.0;
    };
    let dots = |style| matches!(style, BorderStyle::Dotted | BorderStyle::Dashed);
    let size = node.final_layout().size;
    let border = style.get_border();
    let outline = style.get_outline();
    let around = matches!(outline.outline_style, OutlineStyle::BorderStyle(style) if dots(style));
    let offset = outline.outline_offset.to_f32_px().max(0.0) * 8.0;
    [
        (dots(border.border_top_style), size.width),
        (dots(border.border_bottom_style), size.width),
        (dots(border.border_left_style), size.height),
        (dots(border.border_right_style), size.height),
        (around, 2.0f32.mul_add(size.width + size.height, offset)),
    ]
    .into_iter()
    .filter_map(|(dotted, length)| dotted.then_some(length))
    .sum()
}

/// One raster of a document: its physical size, and where it starts in CSS pixels.
///
/// The raster may be taller than the window showing it, so that scrolling only moves pixels
/// which already exist. Layout always follows the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Physical raster width.
    pub width: u32,
    /// Physical raster height.
    pub height: u32,
    /// Physical height of the window onto the document, used for viewport-relative layout.
    pub window_height: u32,
    /// Physical pixels per logical CSS pixel, from the window.
    pub scale: f32,
    /// Selected color scheme, forwarded to Blitz media queries.
    pub dark: bool,
    /// The window's own background, used where the email has none.
    pub paper: [u8; 3],
    /// Whether earlier mail quoted below a reply is laid out too.
    pub quote: bool,
    /// Horizontal CSS scroll offset; clamped to the content extent.
    pub scroll_x: f64,
    /// Vertical CSS scroll offset; clamped to the content extent.
    pub scroll_y: f64,
}

impl View {
    pub(crate) fn validate(self) -> Result<(), Error> {
        if self.width == 0
            || self.height == 0
            || self.window_height == 0
            || self.window_height > MAX_SIDE
            || self.width > MAX_SIDE
            || self.height > MAX_SIDE
            || u64::from(self.width) * u64::from(self.height) > MAX_PIXELS
            || !self.scale.is_finite()
            || !(0.5..=8.0).contains(&self.scale)
            || !self.scroll_x.is_finite()
            || !self.scroll_y.is_finite()
            || self.scroll_x < 0.0
            || self.scroll_y < 0.0
        {
            return Err(Error::Dimensions);
        }
        Ok(())
    }
}

/// One immutable message and its reusable DOM/font/raster resources.
///
/// Construct, paint and drop on one rendering worker, never the UI thread.
/// It exposes no DOM events, navigation, shell or resource-loading authority.
pub struct Document {
    dom: BaseDocument,
    resources: Arc<DenyResources>,
    renderer: VelloCpuImageRenderer,
    links: Arc<[Link]>,
    remote_images: Arc<[String]>,
    quote: Quote,
    /// The paragraphs as the sender wrote them, from the first translation on.
    passages: Option<Vec<Passage>>,
    /// Whether text changed since the last layout.
    rewritten: bool,
    shown: Shown,
    arranged: Option<View>,
}

/// Nothing is fetched and nothing can be navigated to.
fn config(resources: Arc<DenyResources>) -> DocumentConfig {
    DocumentConfig {
        base_url: Some("mailstronaut://message/".into()),
        net_provider: Some(resources),
        navigation_provider: Some(Arc::new(DummyNavigationProvider)),
        shell_provider: Some(Arc::new(DummyShellProvider)),
        font_ctx: Some(fonts::context()),
        ..DocumentConfig::default()
    }
}

/// Whether an image is too small to be looked at, or hidden: it only tells the sender that
/// the mail was opened. One with a class may be hidden in one theme only, as logos are.
fn reports_opening(node: &blitz_dom::Node) -> bool {
    let tiny = |size: &str| {
        let digits = size.trim().trim_end_matches("px").trim_end();
        digits.parse::<f32>().is_ok_and(|size| size <= 2.)
    };
    let attribute = |name| node.data.attr(name).is_some_and(tiny);
    let classless = node.data.attr(blitz_dom::local_name!("class")).is_none();
    attribute(blitz_dom::local_name!("width"))
        || attribute(blitz_dom::local_name!("height"))
        || node
            .data
            .attr(blitz_dom::local_name!("style"))
            .is_some_and(|style| {
                style
                    .split(';')
                    .filter_map(|rule| rule.split_once(':'))
                    .any(|(name, value)| match name.trim() {
                        "width" | "height" | "max-width" | "max-height" => {
                            tiny(value.trim().trim_end_matches("!important"))
                        }
                        "display" => classless && value.trim().starts_with("none"),
                        _ => false,
                    })
            })
}

pub fn set_style(document: &mut BaseDocument, id: blitz_dom::NodeId, style: &str) {
    let name = blitz_dom::QualName::new(None, blitz_dom::ns!(), blitz_dom::local_name!("style"));
    document.mutate().set_attribute(id, name, style);
}

/// Mail draws a button as a link with a background and padding. Blitz does not paint padding
/// on inline boxes, so such a link becomes an inline block, which holds its padding.
fn button_style(node: &blitz_dom::Node, style: &str) -> Option<String> {
    if !node
        .data
        .is_element_with_tag_name(&blitz_dom::local_name!("a"))
    {
        return None;
    }
    let sets = |wanted: &str| {
        style
            .split(';')
            .filter_map(|rule| rule.split_once(':'))
            .any(|(name, _)| name.trim().to_ascii_lowercase().starts_with(wanted))
    };
    (sets("padding") && sets("background") && !sets("display"))
        .then(|| format!("display:inline-block;{style}"))
}

impl Document {
    /// Sanitize and parse a message with a fresh, immutable local raster table.
    ///
    /// # Errors
    /// Rejects excessive HTML/DOM and invalid or excessive local resources.
    pub fn new(html: &str, images: &[InlineImage<'_>]) -> Result<Self, Error> {
        Self::with_remote(html, images, &[])
    }

    /// The same document, with images from the web that the reader asked for.
    ///
    /// # Errors
    /// As [`Self::new`]. An image that cannot be used is left out on its own.
    pub fn with_remote(
        html: &str,
        images: &[InlineImage<'_>],
        remote: &[RemoteImage<'_>],
    ) -> Result<Self, Error> {
        if html.len() > MAX_HTML_BYTES {
            return Err(Error::ContentLimit);
        }
        let images = Arc::new(resources::Images::new(images, remote));
        let html = sanitize(html, images.clone())?;
        let resources = Arc::new(DenyResources {
            blocked: AtomicUsize::new(0),
            images: images.clone(),
        });
        let mut document = BaseDocument::new(config(resources.clone()));
        images.install(&mut document);
        DocumentHtmlParser::parse_into_mutator(&mut document.mutate(), &html);
        let mut pending = vec![(document.root_node().id, 0_usize)];
        let mut count = 0;
        let mut links = Vec::new();
        let mut left_out = Vec::new();
        let mut addresses = Vec::new();
        let mut styles = Vec::new();
        while let Some((id, depth)) = pending.pop() {
            count += 1;
            let node = document.get_node(id).ok_or(Error::ContentLimit)?;
            if depth > MAX_DEPTH || count + pending.len() + node.children.len() > MAX_NODES {
                return Err(Error::ContentLimit);
            }
            pending.extend(node.children.iter().rev().map(|child| (*child, depth + 1)));
            if links.len() < MAX_LINKS
                && node
                    .data
                    .is_element_with_tag_name(&blitz_dom::local_name!("a"))
                && let Some(link) = node
                    .data
                    .attr(blitz_dom::local_name!("href"))
                    .and_then(|raw| Link::parse(raw, &document))
                && !links.contains(&link)
            {
                links.push(link);
            }
            let mut behind = Vec::new();
            let pictures = backdrops::style(node, &images, &mut behind);
            let style = pictures
                .as_deref()
                .or_else(|| node.data.attr(blitz_dom::local_name!("style")));
            if let Some(style) = style
                .and_then(|style| button_style(node, style))
                .or_else(|| tables::style(&document, node, style.unwrap_or_default()))
                .or(pictures)
            {
                styles.push((id, style));
            }
            if let Some(url) = node
                .data
                .is_element_with_tag_name(&blitz_dom::local_name!("img"))
                .then(|| node.data.attr(blitz_dom::local_name!("src")))
                .flatten()
                .and_then(resources::left_out)
            {
                left_out.push(id);
                behind.push(url.to_owned());
            }
            if !reports_opening(node) {
                addresses.append(&mut behind);
            }
        }
        for (id, style) in styles {
            set_style(&mut document, id, &style);
        }
        // An image without an address keeps its place in the layout and draws nothing.
        for id in left_out {
            document.mutate().clear_attribute(
                id,
                blitz_dom::QualName::new(None, blitz_dom::ns!(), blitz_dom::local_name!("src")),
            );
        }
        let mut remote_images = Vec::new();
        for url in addresses {
            if remote_images.len() < MAX_INLINE_IMAGES && !remote_images.contains(&url) {
                remote_images.push(url);
            }
        }
        // Collapsed tables reserve the initial medium border width even where border-style is
        // none, so layout tables would show phantom gutters. Mail without a font is meant to
        // use the reader's, which is a sans-serif one here as in most clients, and the one of the
        // window if that is installed. Both sit at
        // user-agent level, below anything the sender wrote.
        document.add_user_agent_stylesheet(UserAgentStylesheet::parse(
            "table, td, th { border-width: 0; } html { font-family: Inter, sans-serif; } body { font-size: 15px; line-height: 1.5; margin: 12px 24px 24px; }",
        ));
        let quote = quotes::find(&document);
        Ok(Self {
            dom: document,
            quote,
            resources,
            renderer: VelloCpuImageRenderer::new(1, 1),
            links: links.into(),
            remote_images: remote_images.into(),
            passages: None,
            rewritten: false,
            shown: Shown::default(),
            arranged: None,
        })
    }

    /// Whether this message repeats earlier mail below a reply, which can be folded away.
    #[must_use]
    pub const fn has_quote(&self) -> bool {
        !self.quote.is_empty()
    }

    /// The paragraphs of the message, in the order that [`Self::rewrite`] takes them.
    #[must_use]
    pub fn passages(&self) -> Vec<Passage> {
        self.passages
            .clone()
            .unwrap_or_else(|| passages::find(&self.dom, &self.quote.nodes()))
    }

    /// Show other texts in place of the first passages, and what the sender wrote in the rest.
    /// Links, images and the layout stay. Without texts this is the original again.
    pub fn rewrite(&mut self, texts: &[Vec<String>]) {
        let passages = self.passages();
        let mut document = self.dom.mutate();
        for (index, passage) in passages.iter().enumerate() {
            match texts.get(index).and_then(|texts| passage.with(texts)) {
                Some(texts) => texts.for_each(|(id, text)| document.set_node_text(id, text)),
                None => passage
                    .original()
                    .for_each(|(id, text)| document.set_node_text(id, text)),
            }
        }
        drop(document);
        self.passages = Some(passages);
        self.rewritten = true;
    }

    /// Relayout for size/theme changes and rasterize only the visible area.
    /// Oversized scroll requests clamp to content instead of allocating more pixels.
    ///
    /// # Errors
    /// Rejects invalid sizes/scales/coordinates or excessive CSS layout extents.
    pub fn paint(&mut self, view: View) -> Result<Frame, Error> {
        let (origin, content_width, content_height) = self.arrange(view)?;
        let scale = f64::from(view.scale);
        let paper = Color::from_rgb8(view.paper[0], view.paper[1], view.paper[2]);
        // What is below the end of the page is never seen, but a window is always filled.
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "The content is bounded, and the height of the view is as well."
        )]
        let page = (content_height * scale).ceil() as u32;
        let height = view.height.min(page.max(view.window_height));
        self.renderer.resize(view.width, height);
        let mut pixels = Vec::new();
        self.renderer.render_to_vec(
            |scene| {
                let page = Rect::new(0.0, 0.0, view.width.into(), height.into());
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    paper,
                    None,
                    &page,
                    AntiAliasing::Disabled,
                );
                // The document already lays out at the scale of the window; no further zoom applies.
                let (dom, width) = (&mut self.dom, view.width);
                if view.dark {
                    let mut scene = Night::new(scene, scale, paper);
                    blitz_paint::paint_scene(&mut scene, dom, 1.0, width, height, 0, 0);
                } else {
                    blitz_paint::paint_scene(scene, dom, 1.0, width, height, 0, 0);
                }
            },
            &mut pixels,
        );
        Ok(Frame {
            width: view.width,
            height,
            pixels,
            origin_x: origin.x,
            origin_y: origin.y,
            content_width,
            content_height,
            blocked_resources: self.resources.blocked.load(Ordering::Relaxed),
            remote_images: self.remote_images.clone(),
            links: self.links.clone(),
            has_quote: self.has_quote(),
        })
    }

    /// Draw dotted and dashed borders as lines if a page has more of them than can be meant. Each
    /// dot is a shape of its own, and enough of them take all memory.
    fn limit_dots(&mut self) -> Result<(), Error> {
        for _ in 0..3 {
            let mut length = 0.0;
            let mut found = Vec::new();
            self.dom.visit(|id, node| {
                let own = node.element_data();
                let drawn = own.into_iter().flat_map(|own| [own.before, own.after]);
                let drawn = drawn.flatten().filter_map(|id| self.dom.get_node(id));
                let dotted: f32 = drawn.chain([node]).map(dotted).sum();
                if dotted > 0.0 {
                    length += dotted;
                    found.push(id);
                }
            });
            if length < MOST_DOTTED {
                return Ok(());
            }
            for id in found {
                let plain = "border-style:solid!important;outline-style:none!important";
                set_style(&mut self.dom, id, plain);
            }
            self.dom.resolve_at_frame_time();
        }
        Err(Error::ContentLimit)
    }

    /// Lay out for this view and scroll to it. Returns the clamped origin and content size.
    fn arrange(&mut self, view: View) -> Result<(blitz_dom::Point<f64>, f64, f64), Error> {
        self.arranged = None;
        view.validate()?;
        let viewport = Viewport::new(
            view.width,
            view.window_height,
            view.scale,
            if view.dark {
                ColorScheme::Dark
            } else {
                ColorScheme::Light
            },
        );
        let folded = self.quote.set(&mut self.dom, view.quote);
        if std::mem::take(&mut self.rewritten) || folded || self.dom.viewport() != &viewport {
            self.shown.undo(&mut self.dom);
            self.dom.set_viewport(viewport);
            self.dom.resolve_at_frame_time();
            if tables::show_all(&mut self.dom, &mut self.shown) {
                self.dom.resolve_at_frame_time();
            }
            if backdrops::stand_in(&mut self.dom) {
                self.dom.resolve_at_frame_time();
            }
            self.limit_dots()?;
            if tables::size_columns(&mut self.dom) {
                self.dom.resolve_at_frame_time();
            }
        }
        let layout = self.dom.root_element().final_layout();
        let content_width = f64::from(
            layout
                .size
                .width
                .max(layout.scrollable_overflow_rect.right()),
        );
        let content_height = f64::from(
            layout
                .size
                .height
                .max(layout.scrollable_overflow_rect.bottom()),
        );
        if [content_width, content_height]
            .into_iter()
            .any(|n| !n.is_finite() || !(0.0..=MAX_DOCUMENT_SIDE).contains(&n))
        {
            return Err(Error::ContentLimit);
        }
        let scale = f64::from(view.scale);
        let origin = blitz_dom::Point {
            x: view
                .scroll_x
                .min((content_width - f64::from(view.width) / scale).max(0.0)),
            // On whole pixels, so that a page looks the same in every raster of it.
            y: (view
                .scroll_y
                .min((content_height - f64::from(view.height) / scale).max(0.0))
                * scale)
                .round()
                / scale,
        };
        self.dom.set_viewport_scroll(origin);
        self.arranged = Some(view);
        Ok((origin, content_width, content_height))
    }

    /// Turn a CSS document position into the arranged raster's coordinates, which is what
    /// Blitz hit-tests. A position scrolled out of the raster still has a place in the layout.
    fn raster_point(&self, (x, y): (f64, f64)) -> Option<(f32, f32)> {
        if ![x, y]
            .into_iter()
            .all(|n| n.is_finite() && (0.0..=MAX_DOCUMENT_SIDE).contains(&n))
        {
            return None;
        }
        let origin = self.dom.viewport_scroll();
        #[expect(
            clippy::cast_possible_truncation,
            reason = "Blitz's public hit API uses f32; document coordinates are bounded to one million CSS pixels."
        )]
        let point = ((x - origin.x) as f32, (y - origin.y) as f32);
        Some(point)
    }

    /// Clear the passive highlight before painting a different viewport or ending a selection.
    pub fn clear_selection(&mut self) {
        self.dom.clear_text_selection();
    }

    /// Select between two CSS document positions in this view's layout.
    /// Blitz maps both positions to text clusters, orders the range and paints the highlight.
    /// The host alone handles explicit clipboard requests.
    pub fn select_text(
        &mut self,
        view: View,
        anchor: (f64, f64),
        focus: (f64, f64),
    ) -> Option<String> {
        self.clear_selection();
        if self.arranged != Some(view) {
            self.arrange(view).ok()?;
        }
        let position = |point| {
            let (x, y) = self.raster_point(point)?;
            self.dom.find_text_position(x, y)
        };
        let (a, start) = position(anchor)?;
        let (b, end) = position(focus)?;
        self.dom.set_text_selection(a, start, b, end);
        // CSS-generated text need not fit the original message's byte length.
        // Check Blitz's ranges (including its joining spaces) before copying them.
        let ranges = self.dom.get_text_selection_ranges();
        let separators = ranges.len().saturating_sub(1);
        let size = ranges
            .iter()
            .try_fold(separators, |total, (_, start, end)| {
                total.checked_add(end.checked_sub(*start)?)
            });
        if size.is_none_or(|size| size > MAX_HTML_BYTES) {
            self.clear_selection();
            return None;
        }
        self.dom.get_selected_text()
    }

    /// Identify a web link under a CSS document position in this view's layout.
    ///
    /// This reads layout only. It sends no DOM event or navigation request. Unknown,
    /// hidden and unsupported targets fail.
    #[must_use]
    pub fn link_at(&mut self, view: View, x: f64, y: f64) -> Option<Link> {
        if self.arranged != Some(view) {
            self.arrange(view).ok()?;
        }
        let (x, y) = self.raster_point((x, y))?;
        let hit = self.dom.hit(x, y)?;
        let mut id = Some(hit.node_id);
        while let Some(current) = id {
            let node = self.dom.get_node(current)?;
            if node
                .data
                .is_element_with_tag_name(&blitz_dom::local_name!("a"))
            {
                let link = Link::parse(node.data.attr(blitz_dom::local_name!("href"))?, &self.dom)?;
                return Some(link.said(&node.text_content(), &self.dom));
            }
            id = node.parent;
        }
        None
    }
}

#[cfg(test)]
mod tests;
