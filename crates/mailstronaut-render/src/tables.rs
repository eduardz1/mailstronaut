//! Lays out tables as browsers do where Blitz does not. Nearly every newsletter is made of tables.
//!
//! Blitz lays a table out as a grid. It leaves out a cell that a style shows as something else than
//! a cell, with everything in it, and takes the width of a column from its first cell only, and not
//! if that is a percentage.

use std::sync::Arc;

use blitz_dom::{
    BaseDocument, CopyStyleGetters as _, LocalName, Node, NodeId, local_name,
    node::SpecialElementData,
};
use style::{
    selector_parser::RestyleDamage,
    values::{
        computed::{CSSPixelLength, Size},
        specified::box_::{DisplayInside, DisplayOutside},
    },
};
use taffy::{MaxTrackSizingFunction, TrackSizingFunction, style_helpers as size};

use crate::viewport::set_style;

/// The style of a table or cell as browsers take it, if that is another. Its height is the least it
/// can have: in Blitz, what is higher would lie on what comes next. And a picture alone in a cell
/// has no line of text around it, which would be seen as a gap between two pictures.
pub fn style(dom: &BaseDocument, node: &Node, own: &str) -> Option<String> {
    let is = |name: LocalName| node.data.is_element_with_tag_name(&name);
    let cell = is(local_name!("td")) || is(local_name!("th"));
    if !cell && !is(local_name!("table")) {
        return None;
    }
    // A style sheet that insists on another height still has its way.
    let height = height(node, own).map(|height| {
        let insists = if height.contains('!') {
            "!important"
        } else {
            ""
        };
        format!("height:auto{insists};min-height:{height};")
    });
    let line = (cell && only_picture(dom, node)).then_some("line-height:0;font-size:0;");
    (height.is_some() || line.is_some()).then(|| {
        let height = height.unwrap_or_default();
        format!("{own};{height}{}", line.unwrap_or_default())
    })
}

fn height(node: &Node, own: &str) -> Option<String> {
    let rules = own.split(';').filter_map(|rule| rule.split_once(':'));
    let mut heights = rules.filter(|(name, _)| name.trim().eq_ignore_ascii_case("height"));
    if let Some((_, height)) = heights.next_back() {
        return Some(height.to_owned());
    }
    let height = node.data.attr(local_name!("height"))?.trim();
    let (number, unit) = height.strip_suffix('%').map_or_else(
        || (height.trim_end_matches("px"), "px"),
        |number| (number, "%"),
    );
    let number = number.trim().parse::<f32>().ok()?;
    (number.is_finite() && number > 0.0).then(|| format!("{number}{unit}"))
}

/// Whether there is one picture in an element, which can be a link, and nothing else.
fn only_picture(dom: &BaseDocument, node: &Node) -> bool {
    let inner = node.children.iter().filter_map(|id| dom.get_node(*id));
    let something = |node: &&Node| {
        let text = node.text_data();
        text.is_none_or(|text| !text.content.chars().all(|c| c.is_ascii_whitespace()))
            && (text.is_some() || node.is_element())
    };
    let mut inner = inner.filter(something);
    let (Some(first), None) = (inner.next(), inner.next()) else {
        return false;
    };
    first.data.is_element_with_tag_name(&local_name!("img"))
        || first.data.is_element_with_tag_name(&local_name!("a")) && only_picture(dom, first)
}

/// The styles that elements had before [`show_all`], to be put back before the next layout: at
/// another width a cell can be a cell again.
#[derive(Default)]
pub struct Shown(Vec<(NodeId, String)>);

impl Shown {
    pub fn undo(&mut self, dom: &mut BaseDocument) {
        for (id, own) in self.0.drain(..) {
            set_style(dom, id, &own);
            renew(dom, id);
        }
    }
}

/// Lay out what stands in a table without being a part of one. Returns whether there was any, which
/// takes another layout.
pub fn show_all(dom: &mut BaseDocument, shown: &mut Shown) -> bool {
    let mut changes = Vec::new();
    dom.visit(|id, node| {
        if inside(node) == Some(DisplayInside::Table) {
            let mut parts = Parts::default();
            parts.collect(dom, node);
            if parts.odd.is_empty() {
                return;
            }
            if parts.cells {
                changes.extend(parts.odd);
            } else {
                // No cell is left: everything stands below each other.
                let all = parts.table.into_iter().chain([id]);
                changes.extend(all.map(|id| (id, "block")));
            }
        }
    });
    for (id, display) in &changes {
        let own = dom.get_node(*id).and_then(|node| {
            let own = node.data.attr(local_name!("style"));
            own.map(str::to_owned)
        });
        let own = own.unwrap_or_default();
        set_style(dom, *id, &format!("display:{display}!important;{own}"));
        shown.0.push((*id, own));
        renew(dom, *id);
    }
    !changes.is_empty()
}

/// Have an element laid out from the start, with all that is in it. Blitz takes what it left out for
/// done, and never looked into it.
fn renew(dom: &mut BaseDocument, id: NodeId) {
    let mut inner = vec![id];
    while let Some(node) = inner.pop().and_then(|id| dom.get_node_mut(id)) {
        node.insert_damage(RestyleDamage::from_bits_retain(!0));
        node.layout_children.take();
        inner.extend(&node.children);
    }
}

fn inside(node: &Node) -> Option<DisplayInside> {
    Some(node.primary_styles()?.clone_display().inside())
}

/// What a table consists of, without the tables in its cells.
#[derive(Default)]
struct Parts {
    /// Whether there is a cell that is shown as one.
    cells: bool,
    /// Rows and their groups.
    table: Vec<NodeId>,
    /// What Blitz would leave out, and what it has to be instead.
    odd: Vec<(NodeId, &'static str)>,
}

impl Parts {
    fn collect(&mut self, dom: &BaseDocument, parent: &Node) {
        for id in &parent.children {
            let Some(node) = dom.get_node(*id) else {
                continue;
            };
            let Some(display) = node.primary_styles().map(|style| {
                let away = style.clone_position().is_absolutely_positioned();
                (!away).then(|| style.clone_display())
            }) else {
                continue;
            };
            let Some(display) = display.filter(|display| display.outside() != DisplayOutside::None)
            else {
                continue;
            };
            let is = |name: LocalName| node.data.is_element_with_tag_name(&name);
            match display.inside() {
                DisplayInside::TableRow
                | DisplayInside::TableRowGroup
                | DisplayInside::TableHeaderGroup
                | DisplayInside::TableFooterGroup => {
                    self.table.push(*id);
                    self.collect(dom, node);
                }
                DisplayInside::TableCell => self.cells = true,
                _ if is(local_name!("td")) || is(local_name!("th")) => {
                    self.odd.push((*id, "table-cell"));
                }
                _ if is(local_name!("tr")) => {
                    self.odd.push((*id, "table-row"));
                    self.collect(dom, node);
                }
                _ if is(local_name!("tbody")) => {
                    self.odd.push((*id, "table-row-group"));
                    self.collect(dom, node);
                }
                _ => {}
            }
        }
    }
}

/// What the mail says about the width of a column.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Wanted {
    pixels: f32,
    /// Of the table, from 0 to 1. Counts more than pixels.
    share: f32,
}

impl Wanted {
    fn of(node: &Node, padded: bool) -> Self {
        let Some(style) = node.primary_styles() else {
            return Self::default();
        };
        let Size::LengthPercentage(width) = &style.get_position().width else {
            return Self::default();
        };
        if let Some(share) = width.0.to_percentage() {
            return Self {
                pixels: 0.0,
                share: share.0.clamp(0.0, 1.0),
            };
        }
        let mut pixels = width.0.to_length().map_or(0.0, CSSPixelLength::px);
        if pixels > 0.0 && padded {
            let padding = style.get_padding();
            for side in [&padding.padding_left, &padding.padding_right] {
                pixels += side.0.to_length().map_or(0.0, CSSPixelLength::px);
            }
        }
        Self { pixels, share: 0.0 }
    }

    const fn and(self, other: Self) -> Self {
        Self {
            pixels: self.pixels.max(other.pixels),
            share: self.share.max(other.share),
        }
    }
}

/// Give the columns of all tables their widths. Returns whether that changed any, which takes
/// another layout.
pub fn size_columns(dom: &mut BaseDocument) -> bool {
    let mut found = Vec::new();
    dom.visit(|id, node| {
        if let Some(columns) = columns(dom, node) {
            found.push((id, columns));
        }
    });
    let mut changed = false;
    for (id, columns) in found {
        let Some(node) = dom.get_node_mut(id) else {
            continue;
        };
        let table = node.element_data_mut().and_then(|element| {
            let SpecialElementData::TableRoot(table) = &mut element.special_data else {
                return None;
            };
            Arc::get_mut(table)
        });
        let Some(table) = table else {
            continue;
        };
        let columns: Vec<_> = columns.into_iter().map(Into::into).collect();
        if table.style.grid_template_columns != columns {
            table.style.grid_template_columns = columns;
            node.insert_damage(RestyleDamage::RELAYOUT);
            changed = true;
        }
    }
    changed
}

/// The widths of the columns of a table, if the mail says something about them.
fn columns(dom: &BaseDocument, node: &Node) -> Option<Vec<TrackSizingFunction>> {
    use style::computed_values::table_layout::T as TableLayout;

    let SpecialElementData::TableRoot(table) = &node.element_data()?.special_data else {
        return None;
    };
    let fills = !table.style.size.width.is_auto();
    if fills && node.primary_styles()?.clone_table_layout() == TableLayout::Fixed {
        return None;
    }
    let mut wanted = vec![Wanted::default(); table.style.grid_template_columns.len()];
    for (wanted, column) in wanted.iter_mut().zip(&table.columns) {
        *wanted = Wanted::of(dom.get_node(column.node_id)?, false);
    }
    for cell in &table.cells {
        let node = dom.get_node(cell.node_id)?;
        let wide = node.data.attr(local_name!("colspan"));
        if wide.is_none_or(|columns| columns.trim() == "1")
            && let Some(wanted) = wanted.get_mut(usize::from(cell.column))
        {
            *wanted = wanted.and(Wanted::of(node, true));
        }
    }
    let one = wanted.len() == 1 && wanted[0].pixels <= 0.0;
    (!one && wanted.iter().any(|wanted| *wanted != Wanted::default()))
        .then(|| share(&wanted, fills))
}

/// The columns of a table that fills a given width, or is as wide as its columns. No column is
/// narrower than its longest word or picture.
fn share(wanted: &[Wanted], fills: bool) -> Vec<TrackSizingFunction> {
    let mut left = 1.0_f32;
    let shares: Vec<f32> = wanted
        .iter()
        .map(|wanted| {
            let share = wanted.share.min(left);
            left -= share;
            share
        })
        .collect();
    let free = |wanted: &Wanted| *wanted == Wanted::default();
    // Columns with a share of everything that is left to them, and what they weigh.
    let all_shared = left < 0.005 || wanted.iter().all(|wanted| wanted.share > 0.0);
    let pixels_grow = fills && !all_shared && !wanted.iter().any(free);
    wanted
        .iter()
        .zip(shares)
        .map(|(wanted, share)| {
            let most: MaxTrackSizingFunction = if wanted.share > 0.0 && all_shared {
                // Below 1 the weights would leave a part of the table empty.
                size::fr(share.max(0.001) * 1000.0)
            } else if wanted.share > 0.0 {
                size::percent(share)
            } else if wanted.pixels > 0.0 && pixels_grow {
                // A cell is never measured as narrower than it says, but it can be.
                let share = size::fr(wanted.pixels.max(1.0));
                return size::minmax(size::length(0.0), share);
            } else if wanted.pixels > 0.0 {
                size::length(wanted.pixels)
            } else {
                return size::auto();
            };
            size::minmax(size::min_content(), most)
        })
        .collect()
}

#[cfg(test)]
mod tests;
