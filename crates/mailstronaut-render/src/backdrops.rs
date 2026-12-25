//! Pictures behind words. They are left out like all others, and then light words that were meant to
//! stand on a dark picture need something else behind them.

use blitz_dom::{BaseDocument, CopyStyleGetters as _, Node, NodeId, local_name, node::Status};
use style::color::{AbsoluteColor, ColorSpace};

use crate::resources::{self, Images};

/// Stands in for a picture. White reads well on it, and the dark theme leaves it as it is.
const PLATE: &str = "background-color:#4b5362!important;";
/// Words from this lightness on are not seen on a surface that is as light.
const LIGHT: f32 = 0.75;

/// The style of an element with the pictures that are there in it, if that changes anything. The
/// addresses of the others are added to `left_out`.
pub fn style(node: &Node, images: &Images, left_out: &mut Vec<String>) -> Option<String> {
    let own = node.data.attr(local_name!("style")).unwrap_or_default();
    // What mail for old programs has instead. The style of the element comes later and wins.
    let old = node.data.attr(local_name!("background")).map(str::trim);
    let old = old.filter(|address| images.resolve(address).is_some());
    let old = old.filter(|address| !address.contains(['"', '\\', '\n']));
    let written = old.map_or_else(
        || own.to_owned(),
        |address| format!("background-image:url(\"{address}\");{own}"),
    );
    let mut changed = String::new();
    let mut done = 0;
    for address in addresses(&written) {
        let Some(found) = images.resolve(&written[address.clone()]) else {
            continue;
        };
        if let Some(address) = resources::left_out(&found) {
            left_out.push(address.to_owned());
        } else {
            changed.push_str(&written[done..address.start]);
            changed.push_str(&found);
            done = address.end;
        }
    }
    changed.push_str(&written[done..]);
    (changed != own).then_some(changed)
}

/// Where the addresses in a style are. One that is written in another way is not found, and stays
/// left out.
fn addresses(style: &str) -> Vec<core::ops::Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    let lower = style.to_ascii_lowercase();
    while let Some(at) = lower[from..].find("url(") {
        let inside = &style[from + at + 4..];
        let start = style.len() - inside.trim_start().len();
        let quote = style[start..].chars().next().filter(|c| "\"'".contains(*c));
        let start = start + quote.map_or(0, char::len_utf8);
        let Some(length) = style[start..].find(quote.unwrap_or(')')) else {
            break;
        };
        let end = start + style[start..start + length].trim_end().len();
        found.push(start..end);
        from = start + length;
    }
    found
}

/// Put a surface behind light words whose picture is missing and that stand on nothing dark.
/// Returns whether there were any.
pub fn stand_in(dom: &mut BaseDocument) -> bool {
    let mut bare = Vec::new();
    dom.visit(|id, node| {
        let missing = node.element_data().is_some_and(|element| {
            let mut pictures = element.background_images.iter().flatten();
            pictures.any(|picture| !matches!(picture.status, Status::Ok))
        });
        if missing && stands_on_light(dom, id) && has_light_words(dom, id) {
            let own = node.data.attr(local_name!("style")).unwrap_or_default();
            bare.push((id, format!("{PLATE}{own}")));
        }
    });
    for (id, style) in &bare {
        crate::viewport::set_style(dom, *id, style);
    }
    !bare.is_empty()
}

fn lightness(color: &AbsoluteColor) -> f32 {
    color.to_color_space(ColorSpace::Oklab).components.0
}

/// The colour an element has behind it, if one cannot see through it.
fn surface(node: &Node) -> Option<f32> {
    let style = node.primary_styles()?;
    let current = style.clone_color();
    let color = style.get_background().background_color.clone();
    let color = color.resolve_to_absolute(&current);
    (color.alpha > 0.5).then(|| lightness(&color))
}

fn stands_on_light(dom: &BaseDocument, id: NodeId) -> bool {
    let nodes = core::iter::successors(dom.get_node(id), |node| dom.get_node(node.parent?));
    // A page without a colour is white.
    nodes
        .into_iter()
        .find_map(surface)
        .is_none_or(|light| light > LIGHT)
}

/// Whether most of the words in an element are light, without those that have a surface of their own.
fn has_light_words(dom: &BaseDocument, id: NodeId) -> bool {
    let (mut light, mut all) = (0, 0);
    let mut pending = vec![id];
    while let Some(parent) = pending.pop().and_then(|id| dom.get_node(id)) {
        let color = parent.primary_styles().map(|style| style.clone_color());
        let pale = color.is_some_and(|color| color.alpha > 0.5 && lightness(&color) > LIGHT);
        for child in &parent.children {
            let Some(node) = dom.get_node(*child) else {
                continue;
            };
            if let Some(text) = node.text_data() {
                let letters = text.content.split_whitespace().map(str::len).sum::<usize>();
                all += letters;
                light += if pale { letters } else { 0 };
            } else if surface(node).is_none() {
                pending.push(*child);
            }
        }
    }
    light * 2 > all
}

#[cfg(test)]
mod tests;
