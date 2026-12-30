//! The dialog that gives a command other keys.

use gpui::component::{
    ActiveTheme as _, Disableable as _, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    kbd::Kbd,
    label::Label,
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, Focusable as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use mailstronaut_config::keymap::Keymap;

use super::{
    Shortcuts,
    pane::Pane,
    record::{Recorded, Recorder},
    rows::{self, Row},
    table,
};

pub(super) struct Change {
    row: Row,
    place: Option<String>,
    recorder: Entity<Recorder>,
    pane: WeakEntity<Pane>,
    _recorded: Subscription,
}

/// The places to choose from.
const PLACES: [&str; 5] = [
    table::WINDOW,
    table::MAIL,
    table::PAGE,
    "Composer > Input",
    table::BODY,
];

impl Change {
    pub(super) fn show(row: Row, pane: WeakEntity<Pane>, window: &mut Window, cx: &mut gpui::App) {
        let title = SharedString::from(row.title.clone());
        let recorder = Recorder::new("New shortcut", window, cx);
        window.focus(&recorder.focus_handle(cx), cx);
        let panel = cx.new(|cx| Self {
            place: row.place.clone(),
            row,
            pane,
            _recorded: cx.subscribe(&recorder, |_, _, _: &Recorded, cx| cx.notify()),
            recorder,
        });
        window.open_dialog(cx, move |dialog, _, _| {
            let enter = panel.clone();
            dialog
                .title(title.clone())
                .width(px(480.))
                .on_ok(move |_, window, cx| {
                    enter.update(cx, |this, cx| {
                        if this.is_ready(cx) {
                            this.save(window, cx);
                        }
                    });
                    false
                })
                .child(panel.clone())
        });
    }

    /// Why the keys cannot be used.
    fn trouble(&self, cx: &Context<Self>) -> Option<&'static str> {
        let recorder = self.recorder.read(cx);
        let first = recorder.keys.first()?;
        let place = self.place.as_deref();
        let held = first.modifiers.control || first.modifiers.alt || first.modifiers.platform;
        let types = first.key.chars().count() == 1 || first.key == "space";
        // Lists of a message have a meaning of their own for Backspace.
        let wide = place.is_none_or(|place| place == table::WINDOW);
        let deletes = wide && ["backspace", "delete"].contains(&first.key.as_str());
        (!held && (types || deletes) && table::is_typed_in(place)).then_some(
            "This key is needed for typing. Add Ctrl or Alt, or choose a place where nothing is typed, such as the list of mail.",
        )
    }

    /// Whether there is something to save.
    fn is_ready(&self, cx: &Context<Self>) -> bool {
        let recorded = !self.recorder.read(cx).keys.is_empty();
        let moved = self.row.binding.is_some() && self.place != self.row.place;
        (recorded || moved) && self.trouble(cx).is_none()
    }

    /// The shortcuts with this change.
    fn changed(&self, keys: Option<&str>, cx: &Context<Self>) -> Keymap {
        let mut own = cx.global::<Shortcuts>().own.clone();
        let to = keys.map(|keys| (self.place.as_deref(), keys));
        rows::rebind(&mut own, &self.row, to, cx);
        own
    }

    fn finish(&self, own: Keymap, window: &mut Window, cx: &mut Context<Self>) {
        window.close_dialog(cx);
        if super::is_ours(cx) {
            _ = self.pane.update(cx, |pane, cx| pane.store(own, window, cx));
        } else if let Ok(text) = own.to_nix() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            crate::notices::confirm(
                "Copied the whole of keymap.nix with this change. Paste it into your file.",
                window,
                cx,
            );
        }
    }

    fn save(&self, window: &mut Window, cx: &mut Context<Self>) {
        let keys = self.recorder.read(cx).written(cx);
        let keys = Some(keys).filter(|keys| !keys.is_empty());
        let keys = keys.or_else(|| self.row.binding.as_ref().map(|bound| bound.keys.clone()));
        if let Some(keys) = keys {
            self.finish(self.changed(Some(&keys), cx), window, cx);
        }
    }

    fn places(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let now = self.place.clone();
        let this = cx.entity().downgrade();
        let mut places: Vec<Option<String>> = PLACES.map(|place| Some(place.to_owned())).into();
        if !places.contains(&now) {
            places.push(now.clone());
        }
        let name = rows::place_name(now.as_deref());
        Button::new("shortcut-place")
            .outline()
            .label(name)
            .accessibility_label("Where the shortcut works")
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                places.iter().fold(menu, |menu, place| {
                    let (this, place) = (this.clone(), place.clone());
                    let item = PopupMenuItem::new(rows::place_name(place.as_deref()))
                        .checked(place == now)
                        .on_click(move |_, window, cx| {
                            _ = this.update(cx, |this, cx| {
                                this.place.clone_from(&place);
                                window.focus(&this.recorder.focus_handle(cx), cx);
                                cx.notify();
                            });
                        });
                    menu.item(item)
                })
            })
    }

    fn buttons(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let ready = self.is_ready(cx);
        let save = if super::is_ours(cx) {
            "Save"
        } else {
            "Copy as Nix"
        };
        DialogFooter::new()
            .when(self.row.changed, |footer| {
                footer.child(
                    Button::new("shortcut-reset")
                        .outline()
                        .label("Reset")
                        .tooltip("Back to the built-in keys, also if another command has them now")
                        .on_click(cx.listener(|this, _, window, cx| {
                            let mut own = cx.global::<Shortcuts>().own.clone();
                            rows::reset(&mut own, &this.row.command.name, cx);
                            this.finish(own, window, cx);
                        })),
                )
            })
            .when(self.row.binding.is_some(), |footer| {
                footer.child(
                    Button::new("shortcut-remove")
                        .outline()
                        .label("Remove")
                        .tooltip("Leave the command without these keys")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.finish(this.changed(None, cx), window, cx);
                        })),
                )
            })
            .child(
                Button::new("shortcut-save")
                    .primary()
                    .label(save)
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
    }
}

impl Render for Change {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let keys = self.recorder.read(cx).written(cx);
        let row = Row {
            place: self.place.clone(),
            ..self.row.clone()
        };
        let (lost, others): (Vec<_>, Vec<_>) = rows::others(&row, &keys, cx)
            .into_iter()
            .partition(|(_, lost)| *lost);
        let listed = |others: Vec<(String, bool)>| {
            let names: Vec<_> = others.into_iter().map(|(name, _)| name).collect();
            names.join(", ")
        };
        let now = self.row.binding.iter().flat_map(|bound| &bound.strokes);
        let now: Vec<_> = now.cloned().map(Kbd::new).collect();
        let quiet = cx.theme().muted_foreground;
        let trouble = self.trouble(cx);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .text_sm()
            .child(
                div().child(self.row.about).child(
                    // What the file calls it.
                    Label::new(self.row.command.name.clone())
                        .id("shortcut-command")
                        .text_xs()
                        .text_color(quiet),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().mr_1().text_color(quiet).child("Shortcut now"))
                    .when(now.is_empty(), |line| line.child("None"))
                    .children(now),
            )
            .child(self.recorder.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(quiet).child("Works in"))
                    .child(self.places(cx)),
            )
            .children(trouble.map(|trouble| Alert::warning("shortcut-trouble", trouble)))
            .when(!lost.is_empty(), |view| {
                let text = format!("Saving takes these keys from: {}.", listed(lost));
                view.child(Alert::warning("shortcut-lost", text))
            })
            .when(!others.is_empty(), |view| {
                let text = format!("Also used by: {}.", listed(others));
                view.child(Alert::info("shortcut-others", text))
            })
            .when(!super::is_ours(cx), |view| {
                let file = Label::new(super::pane::about_the_file(cx));
                view.child(file.id("shortcut-file").text_color(quiet))
            })
            .child(self.buttons(cx))
    }
}
