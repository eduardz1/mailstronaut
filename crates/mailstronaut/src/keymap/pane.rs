//! The page of Settings that shows all shortcuts and changes them.

use std::sync::Arc;

use gpui::assets::IconName;
use gpui::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    input::{Input, InputEvent, InputState},
    kbd::Kbd,
    label::Label,
    setting::{SettingField, SettingItem, SettingPage},
    table::{Column, DataTable, TableDelegate, TableEvent, TableState},
    tooltip::Tooltip,
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_config::{
    keymap::{self as file, Keymap, Mode},
    source::Ownership,
};
use tokio::runtime::Runtime;

use super::{
    Shortcuts, Source,
    change::Change,
    record::{Recorded, Recorder},
    rows::{self, Row},
};

const COLUMNS: [(&str, f32); 4] = [
    ("Command", 270.),
    ("Shortcut", 200.),
    ("Works in", 160.),
    ("Source", 94.),
];

/// The table: all rows, and which of them are shown.
struct Rows {
    all: Vec<Row>,
    shown: Vec<usize>,
}

impl Rows {
    fn at(&self, place: usize) -> Option<&Row> {
        self.all.get(*self.shown.get(place)?)
    }
}

fn whose(row: &Row, mode: Mode) -> &'static str {
    match &row.binding {
        Some(bound) => match bound.source {
            Source::User => "Changed",
            Source::Mode => name(mode),
            Source::BuiltIn | Source::Kit => "Built in",
        },
        None if row.changed => "Changed",
        None => "",
    }
}

fn keys_as_text(row: &Row) -> String {
    let strokes = row.binding.iter().flat_map(|bound| &bound.strokes);
    strokes.map(Kbd::format).collect::<Vec<_>>().join(" ")
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        COLUMNS.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.shown.len()
    }

    fn column(&self, column: usize, _: &App) -> Column {
        let (name, width) = COLUMNS[column];
        Column::new(name, name).width(px(width)).movable(false)
    }

    fn cell_label(&self, row: usize, column: usize, cx: &App) -> Option<SharedString> {
        let row = self.at(row)?;
        Some(match column {
            0 => row.title.clone().into(),
            1 => keys_as_text(row).into(),
            2 => rows::place_name(row.place.as_deref()).into(),
            _ => whose(row, super::mode(cx)).into(),
        })
    }

    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let place = row;
        let Some(row) = self.at(row) else {
            return div().into_any_element();
        };
        let quiet = cx.theme().muted_foreground;
        let cell = div().truncate();
        match column {
            0 => {
                let about = row.about;
                cell.id(("command", place))
                    .child(row.title.clone())
                    .tooltip(move |window, cx| Tooltip::new(about).build(window, cx))
                    .into_any_element()
            }
            1 => {
                let strokes = row.binding.iter().flat_map(|bound| bound.strokes.clone());
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(strokes.map(Kbd::new))
                    .into_any_element()
            }
            2 => {
                let place = rows::place_name(row.place.as_deref());
                cell.text_color(quiet).child(place).into_any_element()
            }
            _ => {
                let whose = whose(row, super::mode(cx));
                cell.text_color(quiet).child(whose).into_any_element()
            }
        }
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(cx.theme().muted_foreground)
            .child("No command has this name or these keys.")
    }
}

pub struct Pane {
    runtime: Arc<Runtime>,
    table: Entity<TableState<Rows>>,
    search: Entity<InputState>,
    /// While one searches by pressing keys.
    pressed: Option<(Entity<Recorder>, Subscription)>,
    saving: bool,
    _events: Vec<Subscription>,
}

impl Pane {
    pub fn new(runtime: Arc<Runtime>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows = Rows {
            all: Vec::new(),
            shown: Vec::new(),
        };
        let table = cx.new(|cx| {
            TableState::new(rows, window, cx)
                .sortable(false)
                .col_movable(false)
                .col_selectable(false)
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search the shortcuts"));
        let events = vec![
            cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
                InputEvent::Change => this.find(cx),
                InputEvent::PressEnter { .. } => this.change_selected(window, cx),
                InputEvent::Focus | InputEvent::Blur => {}
            }),
            cx.subscribe_in(&table, window, |this, _, event, window, cx| {
                if let TableEvent::DoubleClickedRow(row) = event {
                    this.change(*row, window, cx);
                }
            }),
            cx.observe_global::<Shortcuts>(Self::list),
        ];
        let mut this = Self {
            runtime,
            table,
            search,
            pressed: None,
            saving: false,
            _events: events,
        };
        this.list(cx);
        this
    }

    /// The shortcuts are other ones, or whose they are.
    fn list(&mut self, cx: &mut Context<Self>) {
        let all = rows::list(cx);
        if self.table.read(cx).delegate().all != all {
            self.table
                .update(cx, |table, _| table.delegate_mut().all = all);
            self.find(cx);
        }
        cx.notify();
    }

    /// Show what the search asks for: all its words, or keys that begin like these.
    fn find(&self, cx: &mut Context<Self>) {
        // Only what is in sight is searched for: the keys take the place of the words.
        let (text, pressed) = match &self.pressed {
            Some((keys, _)) => (String::new(), keys.read(cx).written(cx)),
            None => (self.search.read(cx).value().to_lowercase(), String::new()),
        };
        let words: Vec<_> = text.split_whitespace().collect();
        let mode = super::mode(cx);
        self.table.update(cx, |table, cx| {
            let rows = table.delegate_mut();
            let shown = rows.all.iter().enumerate().filter(|(_, row)| {
                let place = rows::place_name(row.place.as_deref());
                let (keys, name) = (keys_as_text(row), &row.command.name);
                let all = format!(
                    "{} {} {place} {keys} {name} {}",
                    row.title,
                    row.about,
                    whose(row, mode)
                );
                let all = all.to_lowercase();
                let begins = row.binding.as_ref().is_some_and(|bound| {
                    bound.keys == pressed || bound.keys.starts_with(&format!("{pressed} "))
                });
                words.iter().all(|word| all.contains(word)) && (pressed.is_empty() || begins)
            });
            rows.shown = shown.map(|(place, _)| place).collect();
            let asked = !words.is_empty() || !pressed.is_empty();
            table.clear_selection(cx);
            if asked && !table.delegate().shown.is_empty() {
                table.set_selected_row(0, cx);
            }
            table.refresh(cx);
        });
        cx.notify();
    }

    fn change_selected(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.table.read(cx).selected_row() {
            self.change(row, window, cx);
        }
    }

    fn change(&self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.table.read(cx).delegate().at(row).cloned() else {
            return;
        };
        if row.sayable {
            Change::show(row, cx.entity().downgrade(), window, cx);
        } else {
            crate::notices::say(
                "This shortcut is part of every text field or list and cannot be changed.",
                window,
                cx,
            );
        }
    }

    fn press_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pressed.take().is_none() {
            let keys = Recorder::new("Keys to search for", window, cx);
            window.focus(&keys.focus_handle(cx), cx);
            let found = cx.subscribe(&keys, |this, _, _: &Recorded, cx| this.find(cx));
            self.pressed = Some((keys, found));
        } else {
            self.search
                .update(cx, |search, cx| search.focus(window, cx));
        }
        self.find(cx);
    }

    fn choose_mode(&mut self, mode: Mode, window: &Window, cx: &mut Context<Self>) {
        let mut own = cx.global::<Shortcuts>().own.clone();
        own.mode = mode;
        self.store(own, window, cx);
    }

    /// Write the shortcuts, and use them once they are written.
    pub(super) fn store(&mut self, own: Keymap, window: &Window, cx: &mut Context<Self>) {
        let shortcuts = cx.global::<Shortcuts>();
        let expected = shortcuts.own.clone();
        if own == expected || self.saving || !super::is_ours(cx) {
            return;
        }
        let Some(path) = shortcuts.path.clone() else {
            // Made-up mail has no file.
            let path = file::FILE.into();
            super::adopt(path, Ok(own), Ownership::Missing, cx);
            cx.global_mut::<Shortcuts>().path = None;
            return;
        };
        let Ok(executable) = std::env::current_exe() else {
            return;
        };
        self.saving = true;
        let job = self.runtime.spawn(async move {
            let cancel = tokio_util::sync::CancellationToken::new();
            file::save(&path, &executable, &expected, &own, &cancel)
                .await
                .map(|()| (path, own))
        });
        cx.spawn_in(window, async move |this, cx| {
            let saved = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match saved {
                    Ok(Ok((path, own))) => {
                        super::adopt(path, Ok(own), Ownership::AppOwned, cx);
                    }
                    Ok(Err(error)) => {
                        let text = format!("Your shortcuts were not saved: {error}.");
                        crate::notices::complain(text, window, cx);
                    }
                    Err(_) => {
                        crate::notices::complain("Your shortcuts were not saved.", window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn page(view: &Entity<Self>, cx: &App) -> SettingPage {
        let (set, table) = (view.downgrade(), view.clone());
        let options = MODES.map(|(_, name)| (name.into(), name.into())).into();
        let mode = SettingField::dropdown(
            options,
            |cx| name(super::mode(cx)).into(),
            move |chosen: SharedString, cx| {
                let Some((mode, _)) = MODES.iter().find(|(_, name)| chosen == *name) else {
                    return;
                };
                let set = set.clone();
                // A setting is not told of the window it is in.
                let Some(window) = cx.active_window() else {
                    return;
                };
                _ = window.update(cx, |_, window, cx| {
                    set.update(cx, |this, cx| this.choose_mode(*mode, window, cx))
                });
            },
        );
        SettingPage::new("Keyboard")
            .resettable(false)
            .group(
                crate::preferences::group().title("Editing").item(
                    SettingItem::new("Editing mode", mode)
                        .description(
                            "Write messages and move through mail with the keys of Vim or Helix. A message then opens in Normal mode: press i to type.",
                        )
                        .keywords(["vim", "helix", "modal", "keyboard", "editor"])
                        .disabled(!super::is_ours(cx)),
                ),
            )
            .group(crate::preferences::group().title("Shortcuts").item(
                SettingItem::render(move |_, _, _| table.clone()).keywords([
                    "shortcuts",
                    "keymap",
                    "keys",
                    "bindings",
                ]),
            ))
    }

    fn bar(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let pressing = self.pressed.is_some();
        let field: AnyElement = self.pressed.as_ref().map_or_else(
            || {
                Input::new(&self.search)
                    .aria_label("Search the shortcuts")
                    .cleanable(true)
                    .into_any_element()
            },
            |(keys, _)| keys.clone().into_any_element(),
        );
        let selected = self.table.read(cx).selected_row();
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(field)
                    .when(pressing, |field| {
                        field.on_key_down(cx.listener(
                            |this, event: &gpui::KeyDownEvent, window, cx| {
                                if event.keystroke.key == "escape" {
                                    cx.stop_propagation();
                                    this.press_keys(window, cx);
                                }
                            },
                        ))
                    }),
            )
            .child(
                Button::new("search-by-keys")
                    .ghost()
                    .icon(IconName::Keyboard)
                    .selected(pressing)
                    .accessibility_label("Search by pressing keys")
                    .tooltip("Search by pressing keys")
                    .on_click(cx.listener(|this, _, window, cx| this.press_keys(window, cx))),
            )
            .child(
                Button::new("change-shortcut")
                    .outline()
                    .label("Change…")
                    .disabled(selected.is_none() || self.saving)
                    .on_click(cx.listener(|this, _, window, cx| this.change_selected(window, cx))),
            )
    }

    /// Where the shortcuts are written.
    fn source(cx: &Context<Self>) -> impl IntoElement + use<> {
        let shortcuts = cx.global::<Shortcuts>();
        let path = shortcuts.path.clone();
        let is_there = !matches!(
            shortcuts.ownership,
            Ownership::Missing | Ownership::Unavailable
        );
        let quiet = cx.theme().muted_foreground;
        let problem = shortcuts.problem.clone();
        div()
            .flex()
            .items_center()
            .gap_2()
            .text_sm()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(Label::new(about_the_file(cx)).id("keymap-file"))
                    .children(path.as_ref().map(|path| {
                        let path = Label::new(path.display().to_string());
                        path.id("keymap-path").text_color(quiet)
                    }))
                    .children(problem.map(|problem| {
                        let problem = Label::new(problem).id("keymap-problem");
                        problem.text_color(cx.theme().warning)
                    })),
            )
            .children(path.as_ref().map(|path| {
                Clipboard::new("copy-keymap-path")
                    .value(path.display().to_string())
                    .accessibility_label("Copy the path of the file")
                    .tooltip("Copy the path of the file")
            }))
            .children(path.filter(|_| is_there).map(|path| {
                Button::new("open-keymap")
                    .outline()
                    .small()
                    .label("Open file")
                    .on_click(move |_, _, cx| cx.open_with_system(&path))
            }))
    }
}

const MODES: [(Mode, &str); 3] = [
    (Mode::Standard, "Standard"),
    (Mode::Vim, "Vim"),
    (Mode::Helix, "Helix"),
];

fn name(mode: Mode) -> &'static str {
    let place = MODES.iter().find(|(known, _)| *known == mode);
    place.map_or("", |(_, name)| *name)
}

/// Whose file the shortcuts are in, for the page and its dialog.
pub(super) fn about_the_file(cx: &App) -> &'static str {
    match cx.global::<Shortcuts>().ownership {
        Ownership::AppOwned => "Your changes are saved in this file, which you can also edit.",
        Ownership::Missing => "Your first change creates this file, which you can also edit.",
        Ownership::Managed => {
            "Home Manager writes this file. Choose a shortcut to copy the change for it."
        }
        Ownership::ReadOnly => {
            "This file is read-only. Choose a shortcut to copy the change for it."
        }
        Ownership::External => {
            "You wrote this file yourself, so Mailstronaut only reads it. Choose a shortcut to copy the change for it."
        }
        Ownership::Unavailable => "The file could not be read.",
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // It scrolls by itself, so it takes what the page has left below the rest.
        let height = (window.viewport_size().height - px(470.)).max(px(220.));
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.bar(cx))
            .child(
                div()
                    .h(height)
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "enter" {
                            this.change_selected(window, cx);
                        }
                    }))
                    .child(
                        DataTable::new(&self.table)
                            .small()
                            .accessibility_label("Shortcuts"),
                    ),
            )
            .child(Self::source(cx))
    }
}
