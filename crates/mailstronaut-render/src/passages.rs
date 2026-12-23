//! The paragraphs of a message, so that it can be read in another language on the same page.

use blitz_dom::{BaseDocument, Node, NodeId, local_name};

/// A longer message is translated up to here.
const MAX_TEXT: usize = 60_000;
/// Elements whose text belongs to the sentence around them.
const INLINE: [&str; 27] = [
    "a", "abbr", "acronym", "b", "bdi", "big", "cite", "code", "data", "del", "em", "font", "i",
    "ins", "kbd", "mark", "q", "s", "small", "span", "strike", "strong", "sub", "sup", "time", "u",
    "var",
];
/// Elements without anything to read.
const SILENT: [&str; 6] = ["head", "script", "style", "title", "template", "noscript"];

/// A run of text in one style.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Piece {
    /// What it says.
    pub text: String,
    /// Whether it is part of a link.
    pub link: bool,
}

/// One paragraph, heading, cell or item, in the pieces its links and emphasis make.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Passage {
    /// The text in reading order.
    pub pieces: Vec<Piece>,
    nodes: Vec<NodeId>,
}

impl Passage {
    /// Each text node with what it says in the original.
    pub(crate) fn original(&self) -> impl Iterator<Item = (NodeId, &str)> {
        self.nodes
            .iter()
            .copied()
            .zip(self.pieces.iter().map(|piece| piece.text.as_str()))
    }

    /// Each text node with its part of a translation, if that fits.
    pub(crate) fn with<'a>(
        &'a self,
        texts: &'a [String],
    ) -> Option<impl Iterator<Item = (NodeId, &'a str)>> {
        (texts.len() == self.nodes.len()).then(|| {
            self.nodes
                .iter()
                .copied()
                .zip(texts.iter().map(String::as_str))
        })
    }
}

fn is(node: &Node, names: &[&str]) -> bool {
    node.data
        .downcast_element()
        .is_some_and(|element| names.contains(&&*element.name.local))
}

fn style_has(node: &Node, wanted: &str) -> bool {
    node.data
        .attr(local_name!("style"))
        .is_some_and(|style| style.replace(' ', "").contains(wanted))
}

/// What the elements around some text make of it.
#[derive(Clone, Copy, Default)]
struct Place {
    link: bool,
    quoted: bool,
    /// Spaces and line breaks are shown as they are.
    kept: bool,
}

/// Text as a page shows it, where every run of space is one.
fn one_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    let mut space = false;
    for letter in text.chars() {
        let blank = letter.is_ascii_whitespace();
        if !blank {
            line.push(letter);
        } else if !space {
            line.push(' ');
        }
        space = blank;
    }
    line
}

struct Walk<'a> {
    document: &'a BaseDocument,
    folded: &'a [NodeId],
    shown: Vec<Passage>,
    quoted: Vec<Passage>,
    open: Passage,
    size: usize,
}

impl Walk<'_> {
    fn close(&mut self, quoted: bool) {
        let passage = std::mem::replace(
            &mut self.open,
            Passage {
                pieces: Vec::new(),
                nodes: Vec::new(),
            },
        );
        let has_words = passage
            .pieces
            .iter()
            .any(|piece| piece.text.chars().any(char::is_alphabetic));
        if !has_words {
            return;
        }
        if quoted {
            self.quoted.push(passage);
        } else {
            self.shown.push(passage);
        }
    }

    fn visit(&mut self, id: NodeId, place: Place) {
        let Some(node) = self.document.get_node(id) else {
            return;
        };
        if let Some(text) = node.text_data() {
            self.size += text.content.len();
            if self.size <= MAX_TEXT && !text.content.is_empty() {
                self.open.nodes.push(id);
                let text = if place.kept {
                    text.content.clone()
                } else {
                    one_line(&text.content)
                };
                self.open.pieces.push(Piece {
                    text,
                    link: place.link,
                });
            }
            return;
        }
        // Mail hides a summary for the message list at the top of the page. A quote is only
        // folded, and can be shown again.
        let folds = self.folded.contains(&id);
        if is(node, &SILENT) || (!folds && style_has(node, "display:none")) {
            return;
        }
        let quoted = place.quoted || folds;
        let apart = !is(node, &INLINE);
        if apart {
            self.close(quoted);
        }
        let inside = Place {
            link: place.link || is(node, &["a"]),
            quoted,
            kept: place.kept || is(node, &["pre"]) || style_has(node, "white-space:pre"),
        };
        for child in &node.children {
            self.visit(*child, inside);
        }
        if apart {
            self.close(quoted);
        }
    }
}

/// The passages of `document`: first those on the page, then those of folded quotes.
///
/// The recursion is as deep as the document, which was limited when it was read.
pub fn find(document: &BaseDocument, folded: &[NodeId]) -> Vec<Passage> {
    let mut walk = Walk {
        document,
        folded,
        shown: Vec::new(),
        quoted: Vec::new(),
        open: Passage {
            pieces: Vec::new(),
            nodes: Vec::new(),
        },
        size: 0,
    };
    walk.visit(document.root_node().id, Place::default());
    let mut passages = walk.shown;
    passages.extend(walk.quoted);
    passages
}

#[cfg(test)]
mod tests {
    use crate::{Document, View};

    const PAGE: &str = "<style>body{margin:0}</style><div style='display:none'>Aperçu</div>
        <h1>Bonjour</h1><table><tr><td>Merci de <a href='https://a.test/'>cliquer
          ici</a> <b>vite</b>.</td><td>42</td></tr></table>
        <div style='white-space:pre-wrap'>Un\n  deux</div>
        <div class='gmail_quote'>Le lundi, Alice a écrit :<blockquote>Ancien</blockquote></div>";

    fn view() -> View {
        View {
            width: 200,
            height: 200,
            window_height: 200,
            scale: 1.,
            dark: false,
            paper: [255; 3],
            quote: false,
            scroll_x: 0.,
            scroll_y: 0.,
        }
    }

    #[test]
    fn passages_follow_the_page_and_leave_out_what_nobody_sees() {
        let document = Document::new(PAGE, &[]).expect("document");
        let passages: Vec<String> = document
            .passages()
            .iter()
            .map(|passage| {
                let pieces = passage.pieces.iter();
                pieces
                    .map(|piece| {
                        if piece.link {
                            format!("[{}]", piece.text)
                        } else {
                            piece.text.clone()
                        }
                    })
                    .collect()
            })
            .collect();
        assert_eq!(
            passages,
            [
                "Bonjour",
                "Merci de [cliquer ici] vite.",
                "Un\n  deux",
                "Le lundi, Alice a écrit :",
                "Ancien"
            ]
        );
    }

    #[test]
    fn other_words_take_their_place_and_the_original_comes_back() {
        let mut document = Document::new(PAGE, &[]).expect("document");
        let original = document.paint(view()).expect("painted");
        let links = original.links.len();
        document.rewrite(&[vec!["A much longer heading than before".into()]]);
        let changed = document.paint(view()).expect("painted");
        assert_ne!(changed.pixels, original.pixels);
        assert!(changed.content_height > original.content_height);
        assert_eq!(changed.links.len(), links);
        // A part that does not fit the passage is not used.
        document.rewrite(&[vec!["one".into(), "too many".into()]]);
        assert_eq!(
            document.paint(view()).expect("painted").pixels,
            original.pixels
        );
        document.rewrite(&[]);
        assert_eq!(
            document.paint(view()).expect("painted").pixels,
            original.pixels
        );
        assert_eq!(document.passages().len(), 5);
    }
}
