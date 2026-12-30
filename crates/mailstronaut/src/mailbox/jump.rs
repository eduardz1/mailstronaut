//! Far moves through the list, for the modes that have keys for them.

use gpui::component::{IndexPath, list::ListState};
use gpui::{Context, ScrollStrategy, Window};

use super::{Rows, choose};

/// Where to go from the chosen row.
#[derive(Clone, Copy)]
pub enum Jump {
    First,
    Last,
    /// Down by half of what is in sight.
    Down,
    /// Up by half of what is in sight.
    Up,
}

pub fn jump(
    list: &mut ListState<Rows>,
    to: Jump,
    window: &mut Window,
    cx: &mut Context<ListState<Rows>>,
) {
    let rows = list.delegate();
    let places: Vec<IndexPath> = (0..rows.sections())
        .flat_map(|section| {
            let places = 0..rows.section(section).len();
            places.map(move |row| IndexPath::new(row).section(section))
        })
        .collect();
    let now = list.selected_index();
    let now = now.and_then(|now| places.iter().position(|place| *place == now));
    let mut half = list.scroll_handle().bounds().size.height / 2.;
    let mut step = 1;
    while half > rows.shape.row() * 2. {
        half -= rows.shape.row();
        step += 1;
    }
    let end = places.len().saturating_sub(1);
    let to = match (to, now) {
        (Jump::Last, _) => end,
        (Jump::Down, Some(now)) => (now + step).min(end),
        (Jump::Up, Some(now)) => now.saturating_sub(step),
        _ => 0,
    };
    if let Some(place) = places.get(to) {
        choose(list, Some(*place), ScrollStrategy::Nearest, window, cx);
    }
}
