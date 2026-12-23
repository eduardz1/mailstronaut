//! Earlier mail repeated below a reply, which a conversation already shows by itself.

use blitz_dom::{BaseDocument, Node, NodeId, QualName, local_name, ns};

/// Classes that mail programs give to the earlier messages they add below a reply. The first
/// is also what this one gives them.
const QUOTES: [&str; 4] = [
    "gmail_quote",
    "yahoo_quoted",
    "protonmail_quote",
    "moz-cite-prefix",
];
/// Classes of a signature, which Thunderbird puts below the quote.
const SIGNATURES: [&str; 2] = ["moz-signature", "gmail_signature"];
/// How a forwarded message starts. That is what its reader is meant to see.
const FORWARDS: [&str; 4] = [
    "forwarded message",
    "message transféré",
    "message transfere",
    "messaggio inoltrato",
];
/// The first and a later line that Outlook writes above earlier mail, in the reader's languages.
const HEADERS: [(&str, &str); 3] = [("from:", "subject:"), ("de", "objet"), ("da:", "oggetto:")];

/// What can be folded away below a reply, and what each part's own style was.
#[derive(Default)]
pub struct Quote {
    parts: Vec<(NodeId, Option<String>)>,
    shown: bool,
}

impl Quote {
    pub const fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    pub fn nodes(&self) -> Vec<NodeId> {
        self.parts.iter().map(|(id, _)| *id).collect()
    }

    /// Show or fold the quote. Returns whether the document must be laid out again.
    pub fn set(&mut self, document: &mut BaseDocument, shown: bool) -> bool {
        if self.parts.is_empty() || self.shown == shown {
            return false;
        }
        self.shown = shown;
        for (id, style) in &self.parts {
            let name = QualName::new(None, ns!(), local_name!("style"));
            match (shown, style) {
                (true, Some(style)) => document.mutate().set_attribute(*id, name, style),
                (true, None) => document.mutate().clear_attribute(*id, name),
                (false, _) => {
                    document
                        .mutate()
                        .set_attribute(*id, name, "display:none !important");
                }
            }
        }
        true
    }
}

fn has_class(node: &Node, classes: &[&str]) -> bool {
    node.data.attr(local_name!("class")).is_some_and(|found| {
        found
            .split_ascii_whitespace()
            .any(|name| classes.contains(&name.trim_start_matches("x_")))
    })
}

fn is_quote(node: &Node) -> bool {
    has_class(node, &QUOTES)
        || node
            .data
            .is_element_with_tag_name(&local_name!("blockquote"))
            && node
                .data
                .attr(local_name!("type"))
                .is_some_and(|kind| kind.eq_ignore_ascii_case("cite"))
}

/// The rule Outlook draws above the sender, date and subject of the earlier message.
fn is_outlook_header(node: &Node, document: &BaseDocument) -> bool {
    if !node
        .data
        .attr(local_name!("style"))
        .is_some_and(|style| style.replace(' ', "").contains("border-top:solid"))
    {
        return false;
    }
    let text = opening(node.id, document);
    HEADERS
        .iter()
        .any(|(first, later)| text.starts_with(first) && text.contains(later))
}

/// The beginning of the text in an element, in lower case.
fn opening(id: NodeId, document: &BaseDocument) -> String {
    let mut text = String::new();
    let mut pending = vec![id];
    while let Some(id) = pending.pop() {
        let Some(node) = document.get_node(id) else {
            continue;
        };
        if let Some(part) = node.text_data() {
            text.push_str(
                &part
                    .content
                    .trim_start_matches(char::is_whitespace)
                    .to_lowercase(),
            );
        }
        if text.len() > 400 {
            break;
        }
        pending.extend(node.children.iter().rev());
    }
    text
}

/// Whether an element, except for a signature, has something to see.
fn has_content(id: NodeId, document: &BaseDocument) -> bool {
    let mut pending = vec![id];
    while let Some(id) = pending.pop() {
        let Some(node) = document.get_node(id) else {
            continue;
        };
        if node.data.is_element_with_tag_name(&local_name!("style"))
            || node.data.is_element_with_tag_name(&local_name!("head"))
            || has_class(node, &SIGNATURES)
        {
            continue;
        }
        if node.data.is_element_with_tag_name(&local_name!("img"))
            || node
                .text_data()
                .is_some_and(|text| !text.content.trim().is_empty())
        {
            return true;
        }
        pending.extend(&node.children);
    }
    false
}

/// Everything beside and above an element that comes after it, or before it.
fn around(id: NodeId, document: &BaseDocument, after: bool) -> Vec<NodeId> {
    let mut result = Vec::new();
    let mut current = id;
    while let Some(parent) = document.get_node(current).and_then(|node| node.parent) {
        let siblings = document
            .get_node(parent)
            .map_or(&[][..], |node| &node.children);
        let Some(place) = siblings.iter().position(|sibling| *sibling == current) else {
            break;
        };
        result.extend(if after {
            &siblings[place + 1..]
        } else {
            &siblings[..place]
        });
        current = parent;
    }
    result
}

/// Find the earlier mail at the end of a message, if folding it hides no answer.
///
/// Answers written between or below quoted lines keep every quote, because they mean nothing
/// without it. So does a message that is only a quote, and one that forwards another.
pub fn find(document: &BaseDocument) -> Quote {
    let mut pending = vec![document.root_node().id];
    while let Some(id) = pending.pop() {
        let Some(node) = document.get_node(id) else {
            continue;
        };
        let outlook = is_outlook_header(node, document);
        if !outlook && !is_quote(node) {
            pending.extend(node.children.iter().rev());
            continue;
        }
        let start = opening(id, document);
        if FORWARDS
            .iter()
            .any(|forward| start.chars().take(80).collect::<String>().contains(forward))
        {
            return Quote::default();
        }
        let follows = around(id, document, true);
        // The line that names the author belongs to the quote after it.
        let answered = !outlook
            && follows.iter().any(|other| {
                document.get_node(*other).is_some_and(|node| {
                    !is_quote(node)
                        && !holds_quote(*other, document)
                        && has_content(*other, document)
                })
            });
        if answered {
            return Quote::default();
        }
        if !around(id, document, false)
            .into_iter()
            .any(|other| has_content(other, document))
        {
            return Quote::default();
        }
        let parts = std::iter::once(id)
            .chain(follows)
            .filter_map(|id| {
                let node = document.get_node(id)?;
                node.element_data()?;
                (!has_class(node, &SIGNATURES)).then(|| {
                    let style = node.data.attr(local_name!("style"));
                    (id, style.map(str::to_owned))
                })
            })
            .collect();
        return Quote { parts, shown: true };
    }
    Quote::default()
}

/// Whether an element is only a wrapper of a quote, with nothing of its own.
fn holds_quote(id: NodeId, document: &BaseDocument) -> bool {
    let mut current = id;
    while let Some(node) = document.get_node(current) {
        if is_quote(node) {
            return true;
        }
        let mut full = node
            .children
            .iter()
            .filter(|child| has_content(**child, document));
        let (Some(only), None) = (full.next(), full.next()) else {
            return false;
        };
        current = *only;
    }
    false
}

#[cfg(test)]
mod tests {
    use crate::{Document, View};

    fn height(document: &mut Document, quote: bool) -> f64 {
        let frame = document
            .paint(View {
                width: 400,
                height: 200,
                window_height: 200,
                scale: 1.0,
                dark: false,
                paper: [255; 3],
                quote,
                scroll_x: 0.0,
                scroll_y: 0.0,
            })
            .expect("raster");
        frame.content_height
    }

    fn folds(html: &str) -> bool {
        let mut document = Document::new(html, &[]).expect("document");
        let (open, folded) = (height(&mut document, true), height(&mut document, false));
        assert!((height(&mut document, true) - open).abs() < 0.5, "{html}");
        assert_eq!(document.has_quote(), folded < open - 10.0, "{html}");
        folded < open - 10.0
    }

    #[test]
    fn earlier_mail_below_a_reply_folds_in_each_programs_form() {
        for html in [
            "<p>Yes.</p><div class='gmail_quote'><div>On Monday, A wrote:</div><blockquote style='margin:20px'><p>Shall we?</p></blockquote></div>",
            "<p>Yes.</p><div class='moz-cite-prefix'>On Monday, A wrote:</div><blockquote type='cite'><p>Shall we?</p><p>A</p></blockquote>",
            "<p>Yes.</p><div class='moz-cite-prefix'>On Monday, A wrote:</div><blockquote type='cite'><p>Shall we?</p><p>A</p></blockquote><div class='moz-signature'>-- <br>B</div>",
            "<div>Yes.<br><div><blockquote type=\"cite\"><div>On Monday, A wrote:</div><div><p>Shall we?</p></div></blockquote></div></div>",
            "<div><p>Yes.</p><div style='border:none;border-top:solid #E1E1E1 1.0pt;padding:3.0pt 0 0 0'><p><b>From:</b> A<br><b>Sent:</b> Monday<br><b>Subject:</b> Plan</p></div><p>Shall we?</p></div>",
        ] {
            assert!(folds(html), "{html}");
        }
    }

    #[test]
    fn what_a_reader_needs_is_never_folded() {
        for html in [
            "<p>Just text.</p>",
            "<blockquote type='cite'><p>Shall we?</p><p>And when?</p></blockquote><p>Yes.</p>",
            "<p>See below.</p><blockquote type='cite'><p>Shall we?</p></blockquote><p>Yes.</p><blockquote type='cite'><p>When?</p></blockquote><p>Now.</p>",
            "<div class='gmail_quote'><blockquote type='cite'><p>Only a quote</p><p>here</p></blockquote></div>",
            "<p>FYI</p><div class='gmail_quote'><div>---------- Forwarded message ---------</div><p>The news</p></div>",
        ] {
            assert!(!folds(html), "{html}");
        }
    }
}
