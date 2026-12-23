//! Retained passive document; only bounded viewport pixels leave its owner thread.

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
    MAX_LINKS, MAX_NODES, MAX_PIXELS, MAX_SIDE, RemoteImage, fonts,
    night::Night,
    passages::{self, Passage},
    quotes::{self, Quote},
    resources, sanitize,
};
use peniko::{
    Color, Fill,
    kurbo::{Affine, Rect},
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const MAX_DOCUMENT_SIDE: f64 = 1_000_000.0;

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
    /// Physical pixels per logical CSS pixel, from the native window.
    pub scale: f32,
    /// Selected native color scheme, forwarded to Blitz media queries.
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
/// Construct, paint and drop on one bounded rendering worker, never the UI thread.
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
    arranged: Option<View>,
}

/// Whether an image is too small to be looked at, or hidden: it only tells the sender that
/// the mail was opened.
fn reports_opening(node: &blitz_dom::Node) -> bool {
    let tiny = |size: &str| {
        let digits = size.trim().trim_end_matches("px").trim_end();
        digits.parse::<f32>().is_ok_and(|size| size <= 2.)
    };
    let attribute = |name| node.data.attr(name).is_some_and(tiny);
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
                        "display" => value.trim().starts_with("none"),
                        _ => false,
                    })
            })
}

/// Mail draws a button as a link with a background and padding. Blitz does not paint padding
/// on inline boxes, so such a link becomes an inline block, which holds its padding.
fn button_style(node: &blitz_dom::Node) -> Option<String> {
    if !node
        .data
        .is_element_with_tag_name(&blitz_dom::local_name!("a"))
    {
        return None;
    }
    let style = node.data.attr(blitz_dom::local_name!("style"))?;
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
        let config = DocumentConfig {
            base_url: Some("mailstronaut://message/".into()),
            net_provider: Some(resources.clone()),
            navigation_provider: Some(Arc::new(DummyNavigationProvider)),
            shell_provider: Some(Arc::new(DummyShellProvider)),
            font_ctx: Some(fonts::context()),
            ..DocumentConfig::default()
        };
        let mut document = BaseDocument::new(config);
        images.install(&mut document);
        DocumentHtmlParser::parse_into_mutator(&mut document.mutate(), &html);
        let mut pending = vec![(document.root_node().id, 0_usize)];
        let mut count = 0;
        let mut links = Vec::new();
        let mut left_out = Vec::new();
        let mut buttons = Vec::new();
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
            if let Some(style) = button_style(node) {
                buttons.push((id, style));
            }
            if let Some(url) = node
                .data
                .is_element_with_tag_name(&blitz_dom::local_name!("img"))
                .then(|| node.data.attr(blitz_dom::local_name!("src")))
                .flatten()
                .and_then(resources::left_out)
            {
                left_out.push((id, (!reports_opening(node)).then(|| url.to_owned())));
            }
        }
        for (id, style) in buttons {
            let name =
                blitz_dom::QualName::new(None, blitz_dom::ns!(), blitz_dom::local_name!("style"));
            document.mutate().set_attribute(id, name, &style);
        }
        // An image without an address keeps its place in the layout and draws nothing.
        let mut remote_images = Vec::new();
        for (id, url) in left_out {
            document.mutate().clear_attribute(
                id,
                blitz_dom::QualName::new(None, blitz_dom::ns!(), blitz_dom::local_name!("src")),
            );
            if let Some(url) = url
                && remote_images.len() < MAX_INLINE_IMAGES
                && !remote_images.contains(&url)
            {
                remote_images.push(url);
            }
        }
        // Collapsed tables reserve the initial medium border width even where border-style is
        // none, so layout tables would show phantom gutters. Mail without a font is meant to
        // use the reader's, which is a sans-serif one here as in most clients. Both sit at
        // user-agent level, below anything the sender wrote.
        document.add_user_agent_stylesheet(UserAgentStylesheet::parse(
            "table, td, th { border-width: 0; } html { font-family: sans-serif; } body { font-size: 15px; line-height: 1.5; margin: 12px 24px 24px; }",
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

    /// Relayout for native size/theme changes and rasterize only the visible area.
    /// Oversized scroll requests clamp to content instead of allocating more pixels.
    ///
    /// # Errors
    /// Rejects invalid sizes/scales/coordinates or excessive CSS layout extents.
    pub fn paint(&mut self, view: View) -> Result<Frame, Error> {
        let (origin, content_width, content_height) = self.arrange(view)?;
        let scale = f64::from(view.scale);
        let paper = Color::from_rgb8(view.paper[0], view.paper[1], view.paper[2]);
        self.renderer.resize(view.width, view.height);
        let mut pixels = Vec::new();
        self.renderer.render_to_vec(
            |scene| {
                let page = Rect::new(0.0, 0.0, view.width.into(), view.height.into());
                scene.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    paper,
                    None,
                    &page,
                    AntiAliasing::Disabled,
                );
                // The document already lays out at the native scale; no further zoom applies.
                let (dom, width, height) = (&mut self.dom, view.width, view.height);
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
            height: view.height,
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
            self.dom.set_viewport(viewport);
            self.dom.resolve_at_frame_time();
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
            y: view
                .scroll_y
                .min((content_height - f64::from(view.height) / scale).max(0.0)),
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
                return Link::parse(node.data.attr(blitz_dom::local_name!("href"))?, &self.dom);
            }
            id = node.parent;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> View {
        View {
            width: 100,
            height: 80,
            window_height: 80,
            scale: 1.0,
            dark: false,
            paper: [255; 3],
            quote: true,
            scroll_x: 0.0,
            scroll_y: 0.0,
        }
    }

    fn center(frame: &Frame) -> &[u8] {
        let index = ((frame.height / 2 * frame.width + frame.width / 2) * 4) as usize;
        &frame.pixels[index..index + 4]
    }

    #[test]
    fn pointer_selection_uses_painted_layout_and_original_unicode_in_either_direction() {
        let html = "<style>body,p { margin: 0; } p { font: 14px monospace; line-height: 24px; }</style><div style='height:200px'></div><p>Café</p><p>世界</p>";
        let mut doc = Document::new(html, &[]).expect("bounded synthetic mail");
        let view = View {
            width: 200,
            height: 96,
            window_height: 96,
            scale: 2.0,
            scroll_y: 200.0,
            ..view()
        };
        let start = (0.1, 210.);
        let end = (99., 234.);
        let plain = doc.paint(view).expect("current layout");
        for (a, b) in [(start, end), (end, start)] {
            assert_eq!(doc.select_text(view, a, b).as_deref(), Some("Café 世界"));
            assert_ne!(doc.paint(view).expect("highlight").pixels, plain.pixels);
        }
        // The same document range survives scrolling to another raster.
        let top = View {
            scroll_y: 0.,
            ..view
        };
        assert_eq!(
            doc.select_text(top, start, end).as_deref(),
            Some("Café 世界")
        );
        doc.clear_selection();
        assert_eq!(
            doc.paint(view).expect("cleared highlight").pixels,
            plain.pixels
        );
        assert!(doc.select_text(view, start, (f64::NAN, 212.)).is_none());
    }

    #[test]
    fn paints_a_bounded_viewport_of_a_long_retained_document_at_native_scale() {
        let html = include_str!("fixtures/viewport.html");
        let mut document = Document::new(html, &[]).expect("retained document");
        let first = document.paint(view()).expect("top viewport");
        assert_eq!(center(&first), &[255, 0, 0, 255]);
        assert!(first.content_height >= 600.0);
        assert_eq!(
            first.pixels.len(),
            100 * 80 * 4,
            "never allocate full document height"
        );
        let second = document
            .paint(View {
                scroll_y: 300.0,
                ..view()
            })
            .expect("scroll");
        assert_eq!(center(&second), &[0, 0, 255, 255]);
        let scaled = document
            .paint(View {
                width: 200,
                height: 160,
                window_height: 160,
                scale: 2.0,
                scroll_y: 300.0,
                ..view()
            })
            .expect("HiDPI");
        assert_eq!(
            center(&scaled),
            &[0, 0, 255, 255],
            "CSS width stays 100 at scale two"
        );
        let wide = document
            .paint(View {
                width: 400,
                height: 160,
                window_height: 160,
                scale: 2.0,
                scroll_y: 300.0,
                ..view()
            })
            .expect("resize");
        assert_eq!(
            center(&wide),
            &[0, 255, 0, 255],
            "CSS media queries use logical width"
        );
        let dark = document
            .paint(View {
                dark: true,
                paper: [10; 3],
                scroll_y: f64::MAX,
                ..view()
            })
            .expect("clamped end");
        let adapted = center(&dark);
        assert!(
            adapted[0] > adapted[2] && adapted[0] < 80,
            "the dark rule's yellow is adapted: {adapted:?}"
        );
        assert_eq!(dark.pixels.len(), first.pixels.len());
    }

    #[test]
    fn invalid_geometry_never_poison_or_expand_a_retained_document() {
        let mut document = Document::new("<div>Safe text</div>", &[]).expect("document");
        for invalid in [
            View {
                scale: f32::NAN,
                ..view()
            },
            View {
                scale: 0.0,
                ..view()
            },
            View {
                scroll_y: f64::INFINITY,
                ..view()
            },
            View {
                scroll_x: -1.0,
                ..view()
            },
            View {
                width: MAX_SIDE + 1,
                ..view()
            },
        ] {
            assert!(matches!(document.paint(invalid), Err(Error::Dimensions)));
        }
        assert!(document.paint(view()).is_ok());
        let mut oversized =
            Document::new("<div style='height:2000000px'>Long</div>", &[]).expect("bounded DOM");
        assert!(matches!(oversized.paint(view()), Err(Error::ContentLimit)));
    }

    #[test]
    fn links_are_web_or_mail_canonical_bounded_and_redacted() {
        let mut html = String::from("<base href='https://unexpected.test/'>");
        for raw in [
            "https://EXAMPLE.test/report?PRIVATE-TOKEN",
            "https://example.test/report?PRIVATE-TOKEN",
            "https://école.test/inscription",
            "https://user:PRIVATE-TOKEN@example.test/",
            "https://user@example.test/",
            "//unexpected.test/relative",
            "/relative",
            "#fragment",
            "mailto:reader@example.test",
            "file:///private",
            "data:text/html,private",
            "javascript:alert(1)",
            "https://example.test/a&#10;b",
            "https://example.test/a b",
            "https://example.test/a\\b",
            "https://example.test/\u{202e}hidden",
        ] {
            use std::fmt::Write as _;
            write!(html, "<a href='{raw}'>Link</a>").expect("synthetic markup");
        }
        let mut document = Document::new(&html, &[]).expect("links document");
        let frame = document.paint(view()).expect("passive pixels");
        assert_eq!(frame.links.len(), 4);
        assert_eq!(
            frame.links[0].as_str(),
            "https://example.test/report?PRIVATE-TOKEN"
        );
        assert_eq!(
            frame.links[1].as_str(),
            "https://xn--cole-9oa.test/inscription"
        );
        assert_eq!(frame.links[2].as_str(), "mailto:reader@example.test");
        assert!(frame.links[2].is_mail() && !frame.links[1].is_mail());
        assert_eq!(frame.links[3].as_str(), "https://example.test/a%20b");
        assert!(!format!("{:?}", frame.links).contains("PRIVATE-TOKEN"));
        let mut many = format!(
            "<a href='https://example.test/{}'>Long</a>",
            "x".repeat(super::super::MAX_LINK_BYTES)
        );
        for index in 0..MAX_LINKS + 10 {
            use std::fmt::Write as _;
            write!(many, "<a href='https://example.test/{index}'>Link</a>")
                .expect("bounded markup");
        }
        let mut document = Document::new(&many, &[]).expect("bounded input");
        let links = document.paint(view()).expect("bounded metadata").links;
        assert_eq!(links.len(), MAX_LINKS);
        assert_eq!(links[0].as_str(), "https://example.test/0");
        assert_eq!(links[MAX_LINKS - 1].as_str(), "https://example.test/127");
    }

    #[test]
    fn link_hits_follow_the_actual_arranged_scroll_scale_and_source() {
        let html = "<style>body{margin:0;}a{display:block;width:100px;height:40px}</style><a href='https://example.test/top'><span>Top</span></a><div style='height:200px'></div><a href='https://example.test/end'><b>End</b></a>";
        let mut document = Document::new(html, &[]).expect("document");
        let frame = document.paint(view()).expect("top frame");
        assert_eq!(
            document.link_at(view(), 10.0, 10.0),
            Some(frame.links[0].clone())
        );
        assert!(document.link_at(view(), 10.0, 70.0).is_none());
        for (x, y) in [(f64::NAN, 10.0), (10.0, f64::INFINITY), (-1.0, 10.0)] {
            assert!(document.link_at(view(), x, y).is_none());
        }
        let end = View {
            scroll_y: f64::MAX,
            ..view()
        };
        document.paint(end).expect("clamped end");
        assert_eq!(
            document.link_at(end, 10.0, 250.0),
            Some(frame.links[1].clone())
        );
        assert_eq!(
            document.link_at(end, 10.0, 10.0),
            Some(frame.links[0].clone()),
            "positions belong to the document, not to the raster"
        );
        let scaled = View {
            width: 200,
            height: 160,
            window_height: 160,
            scale: 2.0,
            ..end
        };
        document.paint(scaled).expect("2x native scale");
        assert_eq!(
            document.link_at(scaled, 10.0, 250.0),
            Some(frame.links[1].clone())
        );
        let mut other = Document::new("<p>Another message, no links</p>", &[]).expect("new source");
        assert!(other.paint(scaled).expect("new frame").links.is_empty());
        assert!(other.link_at(scaled, 10.0, 250.0).is_none());
    }

    #[test]
    fn the_picker_budget_does_not_disable_a_visible_link_later_in_the_document() {
        use std::fmt::Write as _;
        let mut html = "<style>body{margin:0;}</style>".to_owned();
        for index in 0..MAX_LINKS {
            write!(
                html,
                "<a style='display:none' href='https://example.test/{index}'>Hidden</a>"
            )
            .expect("synthetic markup");
        }
        html.push_str("<a style='display:block;width:100px;height:40px' href='https://example.test/unsubscribe'>Unsubscribe</a>");
        let mut document = Document::new(&html, &[]).expect("bounded document");
        let frame = document.paint(view()).expect("visible link");
        assert_eq!(frame.links.len(), MAX_LINKS);
        assert!(
            frame
                .links
                .iter()
                .all(|link| !link.as_str().contains("unsubscribe"))
        );
        assert_eq!(
            document
                .link_at(view(), 10.0, 10.0)
                .expect("current DOM link")
                .as_str(),
            "https://example.test/unsubscribe"
        );
    }

    #[test]
    fn a_link_drawn_as_a_button_keeps_its_padding() {
        let html = "<style>body{margin:0;}</style><a href='https://example.test/' style='background:#ff0000;color:#ff0000;padding:20px 30px'>Go</a>";
        let frame = crate::render(html, 100, 60, false).expect("button");
        assert_eq!(frame.pixels[(4 * 100 + 4) * 4..][..4], [255, 0, 0, 255]);
    }
}
