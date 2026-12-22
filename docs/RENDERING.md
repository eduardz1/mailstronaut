# GPUI Kit + Blitz rendering

This is the current rendering contract. The earlier browser/toolkit experiments
are historical, not an alternative implementation or acceptance of this stack.
See PLAN P01/P06 and `evidence/P01-gpui-blitz.md` for actual progress.

## Native embedding

Use GPUI Kit's published facade, matching GPUI family, standard styled components,
assets, semantic themes, focus and virtualized lists. The facade pins its framework
family, avoiding independently selected incompatible GPUI types. Application code
uses its reexports. Do not enable the optional JavaScript extension runtime.

Native Wayland is mandatory. The published facade compiles Wayland and optional
X11 backend support together; Mailstronaut must select Wayland and never fall back
to an X server. Prove a real window with DISPLAY unset and no XWayland. Runtime
libraries compiled into a distribution are distinct from requiring an X server.
The HTML route uses no separate native window or platform webview.

Use Blitz's `HtmlDocument`/`DocumentConfig`, public viewport/layout APIs and
`blitz_paint::paint_scene`. Render with the matching AnyRender Vello CPU
`ImageRenderer` and supply the owned raster through GPUI's normal image API.
Aviary demonstrates this overall approach; its implementation, optimizations and
vendored patches are not architectural requirements. Begin without those forks.

One bounded worker owns the active document/layout/raster context. Messages to it
carry owned HTML/resources and generation/size/theme requests. Replies contain
owned bounded pixels and metadata. Retire superseded work and ignore stale replies;
never transfer thread-affine DOM/font objects or native GPU resources between UI
and renderer. Render on changes, not on a permanent polling/redraw loop.

## Untrusted content boundary

Use ammonia's HTML parser/allowlist, preserving ordinary tables, text, inline CSS
and safe style rules where supported. Strip scripts, event attributes, frames,
forms/inputs, objects/embeds, base/meta refresh, executable URLs and active content.
Do not sanitize HTML or CSS with regex. A style allowlist alone is not network
policy, and Blitz must not be assumed to enforce browser CSP directives.

Blitz core is modular: omit its networking/window wrappers and any JS runtime.
Install an explicit default-deny `NetProvider`, inert `NavigationProvider` and
inert `ShellProvider`. Those providers grant no filesystem/network, clipboard,
file-dialog, popup, titlebar/native-command or credential authority to mail.
Remote images, styles/imports, fonts, redirects, localhost/private IPs, `file:`,
`data:` HTML/SVG and unknown schemes are denied by default. No ambient cookie or
HTTP cache is attached. System font discovery is an explicit platform input,
not permission for email-specified file paths.

Installed fonts are found once and shared by all documents. Blitz looks for exact family
names only, so the names mail takes for granted (Arial, Helvetica, Times New Roman, Courier
New, Verdana, Tahoma, Calibri) are given stand-ins of the same widths, as the desktop's font
configuration does for browsers. The text of a page's `<title>` is not part of the message.

Each message has a fresh, immutable resource table owned by its document. Resolve
CID descriptors with the MIME library; never interpret a CID/filename as a path.
Phones place photos between paragraphs as parts of their own, without a CID: these are shown
where they stand and are also listed as files.
Only exact known message-local raster resources can be supplied. Reject duplicate
or ambiguous IDs, encoded/traversal variants, missing/retired resources and wrong
content types. Decode dimensions and encoded/decoded bytes must be bounded before
supplying an image to the engine. Active SVG and unbounded embedded data remain
disabled until separately supported and tested.

The retained renderer entry point is `Document::new` followed by `Document::paint`;
`render` and `render_with_images` remain one-frame convenience functions. The host supplies
borrowed, transfer-decoded PNG/JPEG/GIF/WebP bytes and MIME Content-IDs. Each call
validates at most 256 images, 8 MiB encoded per image, and 128 MiB aggregate encoded
plus retained RGBA bytes. An image outside those limits is left out alone. Dimensions are inspected before pixel decode with the same
strict 4096-side limit used during decoding. The image library's decoder allocation
limit is also set for header inspection and decoding, but is best-effort; this is
not a measured process-memory cap, and scratch/font/frame memory is additional.

Ammonia rewrites only exact known `<img src="cid:...">` values into a fresh private
URL namespace. Unknown, encoded, path-like and external image sources are removed.
IDs are case-sensitive conservative ASCII keys up to 255 bytes, never filenames.
The host installs already decoded RGBA with Blitz's public `load_resource` API;
encoded bytes never reach Blitz's own image decoder. Every `NetProvider::fetch`
still drops its handler without I/O, even for supplied images; the independent
cache supplies those pixels. No process-global image registry is retained.

This path is wired into the synthetic Wayland preview and cached HTML reader.
`Projection::inline_rasters` reparses the bounded, revision-checked original with mail-parser and obtains
transfer-decoded raster bytes. It rejects ambiguous/truncated parts, decode
problems and oversized resources; MIME IDs remain opaque data, with the stricter
CID-key/signature/dimension checks applied in the renderer. The owner worker
prepares these resources off the UI thread. Invalid extraction or image validation
omits the local images with a visible notice; otherwise unsupported HTML falls
back to the already loaded native text alternative. CSS CID backgrounds, SVG
and arbitrary data URLs are not enabled. A private namespace is an application
lookup key, not a claim about browser-origin semantics.

Automatic navigation remains inert. Blitz's public layout hit test identifies an
anchor only after the exact current viewport has painted. It does not dispatch a
DOM event. A bounded, deduplicated table of at most 128 canonical HTTP(S) addresses
(4096 encoded bytes each) also supports Kit's native Links menu. Direct clicks
continue to work for valid current-DOM anchors beyond that picker limit. The existing URL
library exposed by Blitz normalizes hosts/path encoding; relative links, controls,
backslashes, bidi embedding/isolate controls, embedded credentials and non-web schemes
are rejected. Normal path spaces become percent-encoded and IDN hosts become ASCII.
Link Debug and application errors omit target values.

The pointer becomes a hand over a link. The renderer reports only whether it is over one, on a
channel of its own, so that moving the mouse never waits behind painting. `mailto:` links open a
draft from the account that received the message and never reach the browser portal.

Only explicit current-message clicks/menu selections invoke ASHPD's browser
portal. Source epoch and current-frame geometry fence
stale actions. Settings, plain-text view and source replacement cancel pending local
waits; timeouts and refusals have visible redacted status with no shell fallback.
An already launched browser cannot be recalled. Kit's button focus handle and
menu navigation support Ctrl+Shift+L/Enter/arrow keys/Escape. The renderer still
has no navigation or native shell authority. There is no login page inside the
reader. Forms and email content do not call native actions, even when a resource
is locally available.

## Images from the web

They are left out until the reader presses "Load images", for that message only. The
renderer never fetches: it names the addresses it left out, and the application
downloads them and opens the document again with their bytes, held to the same decoding
limits as inline images. Images of a pixel or two, or hidden ones, exist to report that a
mail was opened; they are never offered and never loaded.

`mailstronaut-mail`'s `web_images` loads over HTTPS only, eight at a time and for at most
30 seconds. It sends no cookies, referring page or application name. Hosts without a
public name or address are refused, also behind DNS or a redirect. The sender can still
see that somebody loaded the images, when, and from which network address. The choice is
not remembered. CSS backgrounds from the web stay blocked.

## Links drawn as buttons

Blitz does not paint padding on inline boxes. A link whose own style has a background and
padding becomes an inline block, which looks the same elsewhere and keeps its padding.

## Collapsed-table defaults

Blitz (first seen in 0.3.0-beta.2) uses the initial medium cell border width for collapsed-table
layout and painting even when the computed style is `none`. The synthetic empty
2×2 layout regression painted 1,710 black pixels before mitigation. The embedder
adds a user-agent stylesheet `table, td, th { border-width: 0; }`, using Blitz's
public stylesheet API. Author stylesheets and inline border widths override this
low-priority default; explicit red-border controls cover both routes. This avoids
a dependency fork or changing all tables to separate layout. It is a workaround,
not a complete upstream collapsed-border conflict-resolution fix: a sender who
specifies only `border-style` and relies on CSS's initial medium width must also
specify a width to get a visible border. Keep this limitation until Blitz's used
border widths are corrected and the reset can be removed.

## Budgets, layout and lifetime

Initial implementation limits: decoded HTML at most 2 MiB, 40,000 nodes and 400
levels, at most 128 MiB supplied local resources, frame dimensions at most 4096 per
axis and at most 16,777,216 pixels, which covers a 4K HiDPI reader. Validate finite scale/scroll/size values before
allocation or narrowing integer conversions. Tune limits from recorded fixtures,
not from an unbounded document. Rasterize the viewport rather than an entire long
newsletter; reuse the active document and avoid painting unrelated offscreen work.

`Document` now retains that DOM, font context and Vello CPU raster context across
`paint(View)` calls. `View` uses physical width/height, native scale in 0.5–8 and
nonnegative finite CSS scroll coordinates. Scale/media changes go through Blitz's
public viewport API; scroll clamps to the current content extent. CSS extent is
limited to one million pixels per axis before painting. `Frame` reports that
extent for future native scrollbars but contains only viewport-sized RGBA bytes.
The GUI has one document-owner thread, a latest-value request channel and a
one-frame reply channel per window. Native geometry, scroll, scale and theme
changes repaint only the viewport; scroll alone does not relayout the immutable
DOM. Superseded requests coalesce, obsolete replies are ignored, and source changes
or hiding retire the prior DOM/resource table. BGRA conversion runs on that same
owner thread. GPUI's normal image paint API presents the result; there is no
custom GPU interop or forwarded HTML input event.

## HTML text selection

A left-button drag within a painted HTML viewport selects visible text. Ctrl+C
copies the selection while the viewport has focus. The worker maps the anchor
and focus through Blitz's public `find_text_position` and `set_text_selection`
APIs. Blitz paints the highlight and returns selected Unicode text with
`get_selected_text`. The worker limits the copy to 256 KiB and joins inline
roots using Blitz's own text semantics. Only the native host writes to the
clipboard, on an explicit copy action. Normal clicks still resolve links.

Sizes, scroll positions, scale, themes and message changes retire the selection.
Use More → View as plain text for keyboard selection and copying across
viewports. Focused renderer and worker tests cover selection direction, Unicode,
highlighted pixels, stale geometry, source replacement and dragging across a
link. [Native clipboard checks](evidence/P01-cached-html.md#selecting-text-in-the-html-viewport)
exercise pointer selection independently from assistive-technology acceptance.

## Native viewport and text alternative

There is no HTML/text choice to make: every message is one page. Plain text becomes HTML
(`mime/page.rs`) with quotes, wrapping, `format=flowed` and web links, so it uses the same
font, spacing, selection and dark theme as other mail. The native text component remains
for long keyboard selection and assistive technology, under More → View as plain text, and
as the fallback when a page cannot be laid out. Standard
`ScrollHandle` and Kit horizontal/vertical scrollbars own scrolling; a small GPUI
canvas bridge measures their public bounds and paints the matching viewport.
The reader rasterizes more than the visible part and keeps the last finished raster on
screen until its replacement is ready, so scrolling, resizing and theme changes do not
flash an empty page.
Home/End/Page Up/Page Down act on the scroll handle. Invalid native geometry
falls back to text. Successfully presenting a current frame can consume an
existing explicit-open authorization for Seen; layout completion, passive focus,
theme changes and page restoration cannot create one.

The independent privacy probe is `experiments/p01-blitz/privacy.sh` in the pinned
`renderer-probe` shell. It uses an isolated network namespace and observes actual
file/network syscalls with strace. Actual DNS resolution, TCP redirect response
and four readable-file controls precede the denied fixture matrix. The namespace
prevents a test regression from contacting host services; it does not hide socket
attempts from the observer or supply a production sandbox. See the exact tested
scope in [P01 passive/viewport evidence](evidence/P01-passive-viewport.md).

Start with ordinary block/table/inline email layouts, inline CSS and system fonts.
Exercise nested tables, colspan/rowspan, collapsed borders, fixed/relative widths,
long unbroken content, malformed markup, Unicode and missing images. Blitz has
incomplete browser compatibility: document actual limitations and provide a native
text reader instead of silently substituting another engine or stripping all layout.

Use Blitz's viewport color scheme/media handling, so a sender's own dark rules apply.
Few senders write any, so `night.rs` adapts what is painted in the dark theme: light
surfaces take the reader's background, dark text becomes light, and hue is kept. Colors
which already suit a dark page stay. Raster images are never altered. Resize/HiDPI changes
invalidate frames; generations prevent an old width/theme/message from repainting.
Hide/close cancels rendering and releases message data when no longer needed.

The native text reader uses GPUI Kit's `TextareaState`/`Textarea::readonly(true)`
with a bounded MIME text projection, an accessible label and a focus action.
It accepts no edits; selection/copy, wrapping and keyboard scrolling remain the
component's responsibility. Focus and appearance changes never reopen mail or
authorize Seen. The demo includes a synthetic long text alternative alongside
the actual Blitz preview. The Blitz image alone is not an accessibility tree.
The native clipboard checks cover Unicode copy, keyboard navigation/scrolling and
focus. [Accessibility evidence](evidence/P01-accessibility.md) records what the
text component exposes through Wayland/AT-SPI. An accessibility subtree for the
HTML raster remains open.

## Required proof

- Real GPUI Kit Wayland window and Blitz pixels, with DISPLAY unset/no XWayland.
- Synthetic text/table/layout/image fixtures and independent pixel observations;
  test RGBA/BGRA ordering, alpha, physical scale, clipping and stale generations.
- Denied resource/script/form/frame/file/CSS/font/SVG/navigation cases with working
  observer controls. No fetch is not proof if the observer could not see a fetch.
- Message-local raster positive control, CID ambiguity/retirement/isolation and
  oversized/decode-bomb limits. No real mail or user files in fixtures.
- Actual key/focus/copy behavior and accessible text evidence; distinguish headless
  component tests from a real Wayland window and assistive-technology session.
- Long-email layout/scroll response, repeated switches, bounded memory and hidden
  idle CPU; clean exit/drop and cancellation under resize/navigation stress.
- Nix package, installed CLI/config, actual installed Wayland window and Flatpak
  SDK/runtime evidence recorded separately. Source inspection does not close them.

## Selected API sources

- [GPUI Kit facade](https://docs.rs/gpui-kit/1.1.0/gpui_kit/) and
  [getting started](https://gpui-kit.com/docs/getting-started/).
- [Blitz source](https://github.com/DioxusLabs/blitz) and the published 0.3.0-beta.8
  DOM/HTML/paint/traits crates. Keep the four versions aligned.
- [Aviary reference](https://github.com/Catvert/aviary): CPU raster/image embedding;
  inspect exact revisions and patches before drawing compatibility conclusions.
