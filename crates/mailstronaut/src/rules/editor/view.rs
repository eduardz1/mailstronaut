//! What the question looks like.

use gpui::component::{
    ActiveTheme as _, Disableable as _, IconName, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    collapsible::Collapsible,
    dialog::DialogFooter,
    form::{Field, Form},
    h_flex,
    input::Input,
    label::Label,
    radio::{Radio, RadioGroup},
    select::Select,
    v_flex,
};
use gpui::{
    App, ClipboardItem, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Role, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
    px,
};
use mailstronaut_core::mime::alike::Alike;

use super::{Editor, Looking, Place};
use crate::{
    numbers::{grouped, messages},
    rules::words,
};

/// So many subjects are enough to see whether it is the right mail.
const EXAMPLES: usize = 3;

fn title(alike: &Alike) -> String {
    match alike {
        Alike::Website(host) => format!("Everything from {host}"),
        Alike::List { name, .. } => format!("The list {name}"),
        Alike::Sender(address) => format!("Mail from {address}"),
        Alike::Domain(domain) => format!("Everybody at {domain}"),
    }
}

impl Editor {
    fn choices(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let counted = |place: usize| {
            let found = self.fitting.get(place);
            found.map_or_else(String::new, |found| {
                format!(" · {} in the inbox", grouped(found.len() as u64))
            })
        };
        let radios = self.alike.iter().enumerate().map(|(place, alike)| {
            Radio::new(("alike", place)).label(format!("{}{}", title(alike), counted(place)))
        });
        RadioGroup::vertical("alike")
            .gap_2()
            .children(radios)
            .child(Radio::new("exactly").label("Custom conditions"))
            .selected_index(Some(self.chosen.min(self.alike.len())))
            .disabled(self.saving.is_some())
            .on_click(cx.listener(|this, place: &usize, window, cx| {
                this.choose(*place, window, cx);
            }))
    }

    fn conditions(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let alone = self.rows.len() == 1;
        v_flex()
            .w_full()
            .gap_2()
            .when(!alone, |view| {
                view.child(
                    div()
                        .w(px(190.))
                        .child(Select::new(&self.any).accessibility_label("How many have to hold")),
                )
            })
            .children(
                self.rows
                    .iter()
                    .enumerate()
                    .map(|(place, row)| row.render(place, alone, cx)),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("add-condition")
                            .ghost()
                            .icon(IconName::Plus)
                            .label("Add a condition")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_condition(window, cx)),
                            ),
                    )
                    .child(
                        Label::new("Commas separate alternatives.")
                            .text_sm()
                            .text_color(cx.theme().muted_foreground),
                    ),
            )
    }

    fn destination(&self, cx: &App) -> Form {
        let new = self.places.chosen(cx) == Some(Place::New);
        Form::vertical()
            .columns(2)
            .child(
                Field::new()
                    .label("Move to")
                    .col_span(if new { 1 } else { 2 })
                    .child(
                        Select::new(&self.places.state)
                            .placeholder("Choose a folder")
                            .search_placeholder("Search folders…")
                            .accessibility_label("Move to")
                            .w_full(),
                    ),
            )
            .when(new, |form| {
                form.child(
                    Field::new()
                        .label("New folder")
                        .child(Input::new(&self.new_folder).aria_label("Name of the new folder")),
                )
            })
    }

    fn marks(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let icon = if self.more {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let wanted = self.is_wanted(cx);
        Collapsible::new()
            .w_full()
            .open(self.more)
            .child(
                Button::new("rule-more")
                    .ghost()
                    .self_start()
                    .icon(icon)
                    .label("Marks and attention")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.more = !this.more;
                        cx.notify();
                    })),
            )
            .content(
                v_flex()
                    .gap_3()
                    .pt_2()
                    .pl_2()
                    .child(
                        Checkbox::new("rule-read")
                            .label("Mark as read, unless it answers me or mentions me")
                            .checked(self.draft.mark_read && !wanted)
                            .disabled(wanted)
                            .on_click(cx.listener(|this, yes: &bool, _, cx| {
                                this.draft.mark_read = *yes;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("rule-star")
                            .label("Add a star")
                            .checked(self.draft.star)
                            .on_click(cx.listener(|this, yes: &bool, _, cx| {
                                this.draft.star = *yes;
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Label::new("Needs attention").text_sm())
                            .child(div().w(px(200.)).child(
                                Select::new(&self.attention).accessibility_label("Needs attention"),
                            )),
                    ),
            )
    }

    /// How much of the mail that is there already matches, and some of it.
    fn preview(&self, editable: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let found = self.found();
        let words = match found.len() {
            _ if self.looking != Looking::Done => "Looking through the inbox…".to_owned(),
            _ if self.asked(cx).is_empty() => "Say what to look for.".to_owned(),
            0 => "No mail in the inbox matches.".to_owned(),
            1 => "1 message in the inbox matches:".to_owned(),
            many => format!("{} in the inbox match:", messages(many as u64)),
        };
        let muted = cx.theme().muted_foreground;
        let examples = found.iter().take(EXAMPLES).enumerate();
        let examples = examples.map(|(place, subject)| {
            Label::new(subject.clone())
                .id(("example", place))
                .text_sm()
                .text_color(muted)
                .truncate()
        });
        v_flex()
            .w_full()
            .gap_1()
            .child(
                div()
                    .id("fitting")
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .text_sm()
                    .child(words),
            )
            .children(examples)
            .when(editable && !found.is_empty(), |view| {
                let moves = matches!(self.places.chosen(cx), Some(Place::New | Place::Folder(_)));
                let which = match found.len() {
                    1 => "this message".to_owned(),
                    many => format!("these {}", messages(many as u64)),
                };
                let label = if moves {
                    format!("Also move {which} now")
                } else {
                    format!("Also do this for {which}")
                };
                view.child(
                    Checkbox::new("rule-older")
                        .mt_2()
                        .label(label)
                        .checked(self.older)
                        .on_click(cx.listener(|this, yes: &bool, _, cx| {
                            this.older = *yes;
                            cx.notify();
                        })),
                )
            })
    }

    fn footer(&self, editable: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let rule = self.rule(cx);
        let saving = self.saving.is_some();
        let footer = DialogFooter::new().child(
            Button::new("rule-cancel")
                .ghost()
                .label("Cancel")
                .on_click(|_, window, cx| window.close_dialog(cx)),
        );
        if editable {
            return footer.child(
                Button::new("rule-save")
                    .primary()
                    .label(if saving { "Saving…" } else { "Save" })
                    .loading(saving)
                    .disabled(saving || rule.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            );
        }
        // Mailstronaut does not change a file that somebody else writes.
        let nix = rule.and_then(|rule| {
            let value = serde_json::to_value(rule).ok()?;
            mailstronaut_config::native::to_nix(&value).ok()
        });
        footer.child(
            Button::new("copy-rule")
                .primary()
                .label("Copy as Nix")
                .disabled(nix.is_none())
                .on_click(move |_, window, cx| {
                    if let Some(nix) = nix.clone() {
                        cx.write_to_clipboard(ClipboardItem::new_string(nix));
                        crate::notices::confirm("Rule copied.", window, cx);
                    }
                }),
        )
    }
}

/// What to do with a rule that Mailstronaut may not write.
fn by_hand(account: &str, changed: bool) -> String {
    let place = if changed {
        "put it in the place of the old one in"
    } else {
        "add it to"
    };
    format!(
        "Mailstronaut does not change your configuration. Copy the rule, and {place} “rules” of the account “{account}” there."
    )
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editable = self.tools.preferences.read(cx).editable();
        let muted = cx.theme().muted_foreground;
        let of = (self.tools.label.as_ref()).map_or_else(String::new, |name| format!(" of {name}"));
        let gone = self.gone(cx).map(words::folder);
        let note =
            |id: &'static str, text: String| Label::new(text).id(id).text_sm().text_color(muted);
        v_flex()
            .w_full()
            .gap_4()
            .child(note(
                "rule-about",
                format!("For new mail that arrives in the inbox{of}."),
            ))
            .when(!self.alike.is_empty(), |view| view.child(self.choices(cx)))
            .when(
                self.is_exact() && self.looking != Looking::Message,
                |view| view.child(self.conditions(cx)),
            )
            .child(self.destination(cx))
            .when_some(gone, |view, folder| {
                let text = format!("The folder “{folder}” is gone. Choose another one.");
                view.child(Alert::warning("rule-folder", text))
            })
            .when(self.before.is_some(), |view| {
                let text = "Another rule moves this message too. This one will come first.";
                view.child(note("rule-first", text.into()))
            })
            .child(self.marks(cx))
            .child(self.preview(editable, cx))
            .when(!editable, |view| {
                let text = by_hand(&self.account.id, self.changed.is_some());
                view.child(Alert::info("rule-ownership", text))
            })
            .when_some(self.error.clone(), |view, error| {
                view.child(Alert::error("rule-error", error))
            })
            .child(self.footer(editable, cx))
    }
}
