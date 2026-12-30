//! The rules of an account, in Settings.

use std::sync::Arc;

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    Disableable as _, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    label::Label,
    setting::{SettingField, SettingGroup, SettingItem},
};
use gpui::{
    App, Context, Entity, EventEmitter, ParentElement as _, SharedString, Styled as _, Window,
};
use mailstronaut_config::{Account, Rule};
use mailstronaut_core::{store::sorting::Used, worker::Handle};
use tokio::runtime::Runtime;

use super::words;
use crate::{mailbox::dates, numbers::grouped, preferences::Preferences};

/// What is asked of the window.
#[derive(Clone, Copy)]
pub enum Event {
    /// To write a rule, or change the one at this place.
    Edit(Option<usize>),
    /// To use them on all mail in the inbox.
    SortInbox,
}

pub struct List {
    account: Account,
    zone: String,
    store: Handle,
    runtime: Arc<Runtime>,
    preferences: Entity<Preferences>,
    used: Vec<Used>,
    /// The folders that rules name and that are not there.
    missing: Vec<String>,
}

impl EventEmitter<Event> for List {}

/// Where a rule goes, seen from its place.
#[derive(Clone, Copy)]
enum Step {
    Up,
    Down,
}

const KEYWORDS: [&str; 6] = ["rules", "filters", "sort", "folder", "move", "automatic"];

impl List {
    pub fn new(
        account: Account,
        zone: String,
        store: Handle,
        runtime: Arc<Runtime>,
        preferences: Entity<Preferences>,
        cx: &Context<Self>,
    ) -> Self {
        let this = Self {
            account,
            zone,
            store,
            runtime,
            preferences,
            used: Vec::new(),
            missing: Vec::new(),
        };
        this.count(cx);
        this
    }

    /// Show the rules as they are now, and what they did since.
    pub fn configure(&mut self, account: Account, zone: String, cx: &Context<Self>) {
        self.account = account;
        self.zone = zone;
        self.count(cx);
    }

    /// Count again, and note which folders are gone.
    pub fn look_again(&mut self, missing: Vec<String>, cx: &mut Context<Self>) {
        self.count(cx);
        if self.missing != missing {
            self.missing = missing;
            cx.notify();
        }
    }

    fn count(&self, cx: &Context<Self>) {
        let (id, rules) = (self.account.id.clone(), self.account.rules.clone());
        if rules.is_empty() {
            return;
        }
        let store = self.store.clone();
        let job = self
            .runtime
            .spawn(async move { store.rules_used(id, rules).await });
        cx.spawn(async move |this, cx| {
            let used = job.await;
            _ = this.update(cx, |this, cx| {
                if let Ok(Ok(used)) = used {
                    this.used = used;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn step(&self, place: usize, step: Step, window: &Window, cx: &mut Context<Self>) {
        let mut rules = self.account.rules.clone();
        if place >= rules.len() {
            return;
        }
        match step {
            Step::Up if place > 0 => rules.swap(place, place - 1),
            Step::Down if place + 1 < rules.len() => rules.swap(place, place + 1),
            _ => return,
        }
        self.save(&rules, window, cx);
    }

    fn save(&self, rules: &[Rule], window: &Window, cx: &mut Context<Self>) {
        let id = self.account.id.clone();
        self.preferences.update(cx, |preferences, cx| {
            preferences.save_rules(id, rules, window, cx);
        });
    }

    fn ask_to_remove(&self, place: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rule) = self.account.rules.get(place).cloned() else {
            return;
        };
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (this, rule) = (this.clone(), rule.clone());
            dialog
                .confirm()
                .title("Remove this rule?")
                .description("Mail that it sorted stays where it is.")
                .ok_text("Remove")
                .on_ok(move |_, window, cx| {
                    _ = this.update(cx, |this, cx| {
                        let mut rules = this.account.rules.clone();
                        // It can have another place by now.
                        if let Some(place) = rules.iter().position(|one| *one == rule) {
                            rules.remove(place);
                            this.save(&rules, window, cx);
                        }
                    });
                    true
                })
        });
    }

    /// What it does, how often it did, and what keeps it from doing so.
    fn about(&self, place: usize, rule: &Rule) -> String {
        let gone = rule.move_to.as_ref();
        if let Some(gone) = gone.filter(|gone| self.missing.contains(gone)) {
            let folder = words::folder(gone);
            return format!(
                "The folder “{folder}” is gone. Mail that matches stays in the inbox until you choose another folder."
            );
        }
        let used = self.used.get(place).copied().unwrap_or_default();
        let effects = words::effects(rule);
        match used.messages {
            0 => format!("{effects}. Nothing matched yet."),
            many => {
                let today = dates::mailbox_today(&self.zone);
                let last = dates::short_date(used.last, &self.zone, today);
                format!("{effects}. {} matched, last {last}.", grouped(many.into()))
            }
        }
    }

    fn buttons(view: &Entity<Self>, place: usize, count: usize) -> SettingField<SharedString> {
        let view = view.clone();
        SettingField::render(move |options, _, cx| {
            let fixed = options.is_disabled() || !view.read(cx).changeable(cx);
            let button = |id: &'static str, icon: AssetIcon, name: &'static str| {
                Button::new((id, place))
                    .small()
                    .ghost()
                    .icon(icon)
                    .accessibility_label(format!("{name}, rule {}", place + 1))
                    .tooltip(name)
            };
            let step = |step: Step| {
                let view = view.clone();
                move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                    view.update(cx, |this, cx| this.step(place, step, window, cx));
                }
            };
            let (edit, away) = (view.clone(), view.clone());
            h_flex()
                .gap_1()
                .child(
                    button("rule-up", AssetIcon::ArrowUp, "Move up")
                        .disabled(fixed || place == 0)
                        .on_click(step(Step::Up)),
                )
                .child(
                    button("rule-down", AssetIcon::ArrowDown, "Move down")
                        .disabled(fixed || place + 1 == count)
                        .on_click(step(Step::Down)),
                )
                .child(
                    button("rule-edit", AssetIcon::SquarePen, "Change").on_click(
                        move |_, _, cx| {
                            edit.update(cx, |_, cx| cx.emit(Event::Edit(Some(place))));
                        },
                    ),
                )
                .child(
                    button("rule-remove", AssetIcon::Trash, "Remove")
                        .disabled(fixed)
                        .on_click(move |_, window, cx| {
                            away.update(cx, |this, cx| this.ask_to_remove(place, window, cx));
                        }),
                )
        })
    }

    fn changeable(&self, cx: &App) -> bool {
        let preferences = self.preferences.read(cx);
        preferences.editable() && !preferences.busy()
    }

    pub fn group(view: &Entity<Self>, cx: &App) -> SettingGroup {
        let this = view.read(cx);
        let rules = &this.account.rules;
        let group = crate::preferences::group()
            .title("Sorting")
            .description("New mail in the inbox is sorted by these rules, from the top, until one moves it. To make one from mail, choose “Sort mail like this…” in the menu of a message.");
        let group = if rules.is_empty() {
            group.item(
                SettingItem::render(|_, _, _| Label::new("No rules yet.").text_sm())
                    .keywords(KEYWORDS),
            )
        } else {
            group.items(rules.iter().enumerate().map(|(place, rule)| {
                let title = rule.name.clone();
                let title = title.unwrap_or_else(|| words::conditions(rule));
                SettingItem::new(title, Self::buttons(view, place, rules.len()))
                    .description(this.about(place, rule))
                    .keywords(KEYWORDS)
            }))
        };
        let (view, some) = (view.clone(), !rules.is_empty());
        group.item(
            SettingItem::render(move |options, _, _| {
                let button = |id: &'static str, label: &'static str, event: Event| {
                    let view = view.clone();
                    Button::new(id)
                        .outline()
                        .label(label)
                        .disabled(options.is_disabled())
                        .on_click(move |_, _, cx| view.update(cx, |_, cx| cx.emit(event)))
                };
                h_flex()
                    .gap_2()
                    .child(button("add-rule", "Add a rule", Event::Edit(None)).icon(IconName::Plus))
                    .children(some.then(|| {
                        button("sort-inbox", "Sort the inbox now", Event::SortInbox)
                            .tooltip("Also sorts mail that is there already")
                    }))
            })
            .keywords(KEYWORDS),
        )
    }
}
