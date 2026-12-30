# How a message is drawn

Every message is a page of HTML from a stranger. The code is in `mailstronaut-render`; the application's
side of it is `html_reader.rs` and `html_worker.rs`.

1. `core/mime.rs` picks the text of the message. Plain text becomes a page too (`mail/page.rs`), with its
   quotes and web links, so that all mail reads alike.
2. `ammonia` keeps text, layout, styles and pictures, and drops the rest: scripts, forms, frames,
   embedded objects, redirects.
3. [Blitz](https://github.com/DioxusLabs/blitz) lays it out, and AnyRender paints the part that is visible,
   with some more around it, on the CPU.
4. The window shows the pixels like any picture, with Kit's scroll bars. They come in strips of 256 lines
   (`html_worker/strips.rs`), because GPUI copies a picture to the graphics card in the frame that first
   shows it, and a page at once takes longer than a frame may. A strip that did not change stays the same
   picture, so scrolling copies only what is new.

One thread owns the open page and everything Blitz made of it. It is sent the page and what is visible,
and answers with pixels. Only the latest request counts, and an answer for a message, size or theme that
is no longer shown is dropped. The last picture stays until the next one is ready, so nothing flickers.

A page can be made to take minutes. After a second at one page the thread is left to itself, and the next
message gets a new one. After eight seconds the reader shows the plain text instead.

## What a message cannot do

- **Reach the network or a file.** Blitz is built without its network part, and what it asks for
  anything outside the page always says no. `checks/reader/privacy.sh` watches the system calls of the
  renderer with hostile mail, after showing that it would see them.
- **Run anything.** There is no JavaScript engine.
- **Open a link by itself.** A click finds the link at that place in the picture that is shown. The address
  is checked, with only `http`, `https` and `mailto` allowed, and handed to the desktop. While the pointer is
  on a link its real address stands at the lower edge, and a link whose words name another site than the one
  it leads to asks first.
- **Seem to be from somebody else.** Characters that nobody sees or that turn the writing around are left
  out of names and file names, a name that is an address gives way to the real one, and the address stays in
  sight beside a long name (`core/mime/extract.rs`, `store/mailbox.rs`).
- **Be too large.** A page may have 2 MiB, 40,000 elements and 400 levels; a picture of the page 4096 pixels
  a side. What does not fit is shown as plain text. Of a longer text the first 2 MiB are shown, and the
  reader says so.

## Pictures

Pictures inside the message are found by their Content-ID, which only ever finds a part of the same
message. PNG, JPEG, GIF and WebP are decoded by the `image` library within limits: 256 pictures, 16 MiB each
and 128 MiB together. Larger ones than a page has room for are made smaller. SVG is not shown. Phones put photos between paragraphs without a Content-ID; those are
shown where they stand.

Pictures from the web are left out until the reader presses **Load images**, for that message only. The
menu beside it always loads those in mail from this sender, or from a website, and Settings lists who is
allowed. That is kept in the database (`image_sources`) and not in the configuration, which Home Manager
may own. A sender is its whole address, and a website the exact name of the host. A message
with several senders counts for none of them. Anybody can write any address as the sender, so nothing
loads by itself in Junk.

The renderer never fetches: it lists the addresses, and `mail/web_images.rs` loads them over HTTPS, without
cookies, a referring page or the name of the application. Addresses in the own network are refused, also
behind a redirect. Pictures of a pixel or two only report that a mail was opened, and are never offered,
nor are hidden ones, unless they have a class: a logo can have one picture for each theme. The sender can
still see that somebody loaded the others.

Pictures behind words, in the style of an element or its old `background` attribute, are treated the same.
Those of a style sheet are not offered. While one is missing, light words that would stand on a light page
get a dark surface behind them (`backdrops.rs`).

## The dark theme

A page that has dark colours of its own uses them. For the others `night.rs` changes the colours while they
are painted: light surfaces take the background of the window, dark text becomes light, and the hue stays.
Something as high as a button and in a strong colour keeps it, with the words on it. Pictures are never
changed.

## Text, keyboard and screen readers

Text is selected by dragging and copied with Ctrl+C. A screen reader gets the text of the page as the name
of the message. **View as plain text** has the same text in a text field, for selecting with the keyboard.
It is also shown when a page cannot be laid out.

## Where Blitz needs help

- It looks for fonts by their exact name. Arial, Times New Roman, Calibri and others that mail takes for
  granted get stand-ins with the same widths.
- It draws a border around cells of a table with `border-collapse` even without a border style. A style
  sheet sets the width to 0, which every width in the mail overrides. A mail that names only the style of a
  border shows none.
- It does not paint the padding of inline boxes. A link with a background and padding, which is how mail
  makes buttons, becomes an inline block.
- It draws every dot of a border as a shape. Enough of them take all memory, so a page with 400,000 pixels
  of dotted and dashed lines gets plain ones.
- It lays a table out as a grid, and newsletters are made of tables. `tables.rs` puts right what differs
  from browsers. A cell with another `display`, such as `flex` or `block`, was left out with everything in
  it: it becomes a cell again, or all parts of the table become blocks if none of them is a cell. Widths
  in percent, and those below the first row, had no effect: the columns get them after the first layout,
  and never less than their longest word. A height was fixed, so that more content lay on what comes next:
  it is the least height now.
- It is not a browser: some layouts will look different.

## Versions

The four `blitz-*` crates belong together, and so do they and `anyrender`. After an update, run the tests of
`mailstronaut-render`, `checks/reader/privacy.sh` and the checks named `reader/…`, and look at real
newsletters in both themes.
