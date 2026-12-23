//! The sections of the page.

use gpui::component::{
    ActiveTheme as _, Disableable as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    combobox::Combobox,
    description_list::DescriptionList,
    label::Label,
    setting::{NumberFieldOptions, SettingField, SettingGroup, SettingItem},
    time_field::TimeField,
    toolbar::Toolbar,
};
use gpui::{
    App, Context, Entity, IntoElement as _, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use mailstronaut_config::source::Ownership;

use super::{Event, Preferences, values::Values, writing::Operation};

impl Preferences {
    pub fn source_details(view: &Entity<Self>, cx: &App) -> DescriptionList {
        let state = view.read(cx);
        let path = state.snapshot.path.as_ref().map_or_else(
            || "No configuration path is available.".to_owned(),
            |path| path.display().to_string(),
        );
        DescriptionList::vertical()
            .columns(1)
            .item(
                "Source",
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(path.clone()))
                    .child(
                        Clipboard::new("copy-source")
                            .value(path)
                            .accessibility_label("Copy configuration path")
                            .tooltip("Copy configuration path"),
                    )
                    .into_any_element(),
                1,
            )
            .item("Last reload", state.last_reload(), 1)
    }

    pub fn ownership_label(&self) -> &'static str {
        if self
            .snapshot
            .config
            .as_ref()
            .is_some_and(|config| config.managed)
        {
            Ownership::Managed.label()
        } else if self.snapshot.ownership == Ownership::AppOwned {
            "These settings are saved to this Nix file. Home Manager declarations apply again on activation."
        } else {
            self.snapshot.ownership.label()
        }
    }

    pub fn last_reload(&self) -> String {
        self.last_reload.map_or_else(
            || "Not loaded".into(),
            |time| {
                let zone = crate::mailbox::dates::local_zone(
                    self.snapshot
                        .config
                        .as_ref()
                        .and_then(|config| config.time_zone.as_deref()),
                );
                crate::mailbox::dates::date(time, &zone)
            },
        )
    }

    fn bind<T: Clone + Default + 'static>(
        view: &Entity<Self>,
        get: fn(&Values) -> T,
        set: fn(&mut Values, T),
    ) -> (impl Fn(&App) -> T + 'static, impl Fn(T, &mut App) + 'static) {
        let (read, write) = (view.clone(), view.clone());
        (
            move |cx| read.read(cx).draft.as_ref().map_or_else(T::default, get),
            move |value, cx| {
                write.update(cx, |this, cx| {
                    if this.editable()
                        && !this.busy()
                        && let Some(draft) = &mut this.draft
                    {
                        set(draft, value);
                        this.error = None;
                        cx.emit(Event::Changed);
                    }
                });
            },
        )
    }

    pub fn appearance(view: &Entity<Self>, cx: &App) -> SettingGroup {
        let disabled = !view.read(cx).editable() || view.read(cx).busy();
        let (get, set) = Self::bind::<SharedString>(
            view,
            |v| v.appearance.clone().into(),
            |v, value| v.appearance = value.to_string(),
        );
        SettingGroup::new().title("Appearance").item(
            SettingItem::new(
                "Appearance",
                SettingField::dropdown(
                    vec![
                        ("system".into(), "System".into()),
                        ("light".into(), "Light".into()),
                        ("dark".into(), "Dark".into()),
                    ],
                    get,
                    set,
                ),
            )
            .description(
                "Save to apply your preferred theme. The toolbar toggle is a temporary preview.",
            )
            .disabled(disabled),
        )
    }

    pub fn sync(view: &Entity<Self>, cx: &App) -> SettingGroup {
        let disabled = !view.read(cx).editable() || view.read(cx).busy();
        let (get, set) = Self::bind(view, |v| v.automatic, |v, value| v.automatic = value);
        let (get_background, set_background) =
            Self::bind(view, |v| v.background, |v, value| v.background = value);
        let (get_poll, set_poll) =
            Self::bind(view, |v| v.poll_seconds, |v, value| v.poll_seconds = value);
        let (get_days, set_days) =
            Self::bind(view, |v| v.initial_days, |v, value| v.initial_days = value);
        SettingGroup::new()
            .title("Synchronization")
            .item(
                SettingItem::new("Sync automatically", SettingField::switch(get, set))
                    .description("Check configured accounts while Mailstronaut is running.")
                    .disabled(disabled),
            )
            .item(
                SettingItem::new("Keep running after closing", SettingField::switch(get_background, set_background))
                    .description(if ashpd::is_sandboxed() {
                        "Background permission for Flatpak is not available yet."
                    } else {
                        "Keep syncing and reminders active after the window closes. Press Ctrl+Q to quit completely."
                    })
                    .disabled(disabled || ashpd::is_sandboxed()),
            )
            .item(
                SettingItem::new(
                    "Poll interval (seconds)",
                    SettingField::number_input(
                        NumberFieldOptions {
                            min: 30.,
                            max: 86400.,
                            step: 30.,
                        },
                        get_poll,
                        set_poll,
                    ),
                )
                .disabled(disabled),
            )
            .item(
                SettingItem::new("History limit (days)", SettingField::number_input(
                    NumberFieldOptions { min: 0., max: 3650., step: 1. }, get_days, set_days,
                )).description("0 fetches all history. A limit affects future fetching; it does not delete cached mail.").disabled(disabled),
            )
    }

    pub fn notifications(view: &Entity<Self>, cx: &App) -> SettingGroup {
        let disabled = !view.read(cx).editable() || view.read(cx).busy();
        let (get, set) = Self::bind(
            view,
            |v| v.notifications,
            |v, value| v.notifications = value,
        );
        let (get_preview, set_preview) =
            Self::bind(view, |v| v.previews, |v, value| v.previews = value);
        SettingGroup::new()
            .title("Notifications")
            .item(
                SettingItem::new(
                    "Notify me about new mail and reminders",
                    SettingField::switch(get, set),
                )
                .disabled(disabled),
            )
            .item(
                SettingItem::new(
                    "Include message previews",
                    SettingField::switch(get_preview, set_preview),
                )
                .description("Notification previews can reveal private mail on screen.")
                .disabled(disabled),
            )
    }

    /// Everything here runs on this computer, so there is only something to turn off.
    pub fn priority(
        view: &Entity<Self>,
        cx: &App,
        related: Option<crate::mail_semantic::State>,
    ) -> SettingGroup {
        const KEYWORDS: [&str; 7] = [
            "priority",
            "attention",
            "deadline",
            "model",
            "related",
            "search",
            "private",
        ];
        let disabled = !view.read(cx).editable() || view.read(cx).busy();
        let (enabled, set_enabled) =
            Self::bind(view, |v| v.priority, |v, value| v.priority = value);
        let related = related.map_or_else(
            || "This installation has no language model, so simpler rules decide what needs attention and search finds only the words you type.".to_owned(),
            crate::mail_semantic::State::label,
        );
        SettingGroup::new()
            .title("On this device")
            .description("Mailstronaut reads your mail on this computer only. Nothing is sent anywhere.")
            .item(
                SettingItem::new(
                    "Show what needs attention",
                    SettingField::switch(enabled, set_enabled),
                )
                .description("Unread mail that asks you for something comes first. Mail with a deadline stays there after you read it, until the date passes, you answer or you dismiss it.")
                .keywords(KEYWORDS)
                .disabled(disabled),
            )
            .item(
                SettingItem::render(move |_, _, cx| {
                    Label::new(related.clone())
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                })
                .keywords(KEYWORDS),
            )
    }

    pub fn pictures(view: &Entity<Self>, cx: &App) -> SettingGroup {
        let disabled = !view.read(cx).editable() || view.read(cx).busy();
        let (enabled, set_enabled) =
            Self::bind(view, |v| v.pictures, |v, value| v.pictures = value);
        SettingGroup::new().title("Pictures").item(
            SettingItem::new(
                "Show pictures of the people who write to you",
                SettingField::switch(enabled, set_enabled),
            )
            .description("Looked up at Libravatar, which also asks Gravatar. It is sent a code made from each address, and can recognise the addresses it knows. Everybody else keeps their initials.")
            .keywords(["avatar", "Gravatar", "Libravatar", "photo", "sender"])
            .disabled(disabled),
        )
    }

    pub fn assistants(view: &Entity<Self>, cx: &App) -> SettingGroup {
        let disabled = !view.read(cx).editable() || view.read(cx).busy();
        let (enabled, set_enabled) =
            Self::bind(view, |v| v.assistants, |v, value| v.assistants = value);
        SettingGroup::new().title("Assistants").item(
            SettingItem::new(
                "Let assistants on this computer read mail",
                SettingField::switch(enabled, set_enabled),
            )
            .description("Programs such as Claude Code can search and read your mail and leave drafts, through \"mailstronaut mcp\". They cannot send, move or delete anything. An assistant that runs online sends what it reads to its provider.")
            .keywords(["assistant", "MCP", "Claude", "LLM", "AI"])
            .disabled(disabled),
        )
    }

    pub fn spelling(view: &Entity<Self>, cx: &App) -> SettingGroup {
        const KEYWORDS: [&str; 4] = ["spelling", "dictionary", "language", "Hunspell"];
        let disabled = !view.read(cx).editable() || view.read(cx).busy();
        let installed = &view.read(cx).dictionaries;
        let (enabled, set_enabled) =
            Self::bind(view, |v| v.spelling, |v, value| v.spelling = value);
        let group = SettingGroup::new().title("Spelling");
        if installed.is_empty() {
            return group.item(
                SettingItem::render(|_, _, cx| {
                    Label::new("No Hunspell dictionaries are installed. With Home Manager, name some in programs.mailstronaut.dictionaries.")
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                })
                .keywords(KEYWORDS),
            );
        }
        let checking = view.read(cx).draft.as_ref().is_some_and(|v| v.spelling);
        let group = group.item(
            SettingItem::new(
                "Check spelling while you write",
                SettingField::switch(enabled, set_enabled),
            )
            .description("Every paragraph is checked in its own language. Right-click a marked word for corrections.")
            .keywords(KEYWORDS)
            .disabled(disabled),
        );
        installed.iter().fold(group, |group, name| {
            let (read, write) = (view.clone(), view.clone());
            let (shown, changed) = (name.clone(), name.clone());
            let language = name.split(['_', '-']).next().unwrap_or(name);
            group.item(
                SettingItem::new(
                    format!("{} · {name}", crate::languages::name(language)),
                    SettingField::switch(
                        move |cx| read.read(cx).uses(&shown),
                        move |on, cx| write.update(cx, |this, cx| this.set_uses(&changed, on, cx)),
                    ),
                )
                .keywords(KEYWORDS)
                .disabled(disabled || !checking),
            )
        })
    }

    /// Which directions are installed, and the language to read mail in.
    pub fn translation(
        view: &Entity<Self>,
        installed: Option<&crate::translation::Translation>,
        cx: &App,
    ) -> SettingGroup {
        const KEYWORDS: [&str; 4] = ["translate", "translation", "language", "model"];
        let disabled = !view.read(cx).editable() || view.read(cx).busy();
        let group = SettingGroup::new().title("Translation");
        let Some(installed) = installed else {
            return group.item(
                SettingItem::render(|_, _, cx| {
                    Label::new("No translation models are installed. With Home Manager, name some in programs.mailstronaut.translations, such as \"fr-en\" for French to English.")
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                })
                .keywords(KEYWORDS),
            );
        };
        let name = crate::languages::name;
        let mut known: Vec<&str> = installed.directions().map(|(_, to)| to).collect();
        known.sort_unstable();
        known.dedup();
        let choices = std::iter::once(("".into(), "Desktop language".into()))
            .chain(
                known
                    .into_iter()
                    .map(|to| (to.to_owned().into(), name(to).to_owned().into())),
            )
            .collect();
        let directions: Vec<String> = installed
            .directions()
            .map(|(from, to)| format!("{} to {}", name(from), name(to)))
            .collect();
        let (get, set) = Self::bind::<SharedString>(
            view,
            |v| v.into.clone().into(),
            |v, value| v.into = value.to_string(),
        );
        group.item(
            SettingItem::new("Read mail in", SettingField::dropdown(choices, get, set))
                .description(format!(
                    "Mail in another language can be translated on this computer. Installed: {}.",
                    directions.join(", ")
                ))
                .keywords(KEYWORDS)
                .disabled(disabled),
        )
    }

    fn uses(&self, dictionary: &str) -> bool {
        self.draft.as_ref().is_some_and(|draft| {
            draft
                .dictionaries
                .as_ref()
                .is_none_or(|chosen| chosen.iter().any(|name| name == dictionary))
        })
    }

    fn set_uses(&mut self, dictionary: &str, on: bool, cx: &mut Context<Self>) {
        if !self.editable() || self.busy() {
            return;
        }
        let chosen: Vec<String> = self
            .dictionaries
            .iter()
            .filter(|name| {
                if *name == dictionary {
                    on
                } else {
                    self.uses(name)
                }
            })
            .cloned()
            .collect();
        let every = chosen.len() == self.dictionaries.len();
        let Some(draft) = &mut self.draft else { return };
        draft.dictionaries = (!every).then_some(chosen);
        self.error = None;
        cx.emit(Event::Changed);
    }

    pub fn times(view: &Entity<Self>, cx: &App) -> SettingGroup {
        let disabled = !view.read(cx).editable() || view.read(cx).busy();
        let zone = view.read(cx).zone.clone();
        let morning = view.read(cx).morning.clone();
        let evening = view.read(cx).evening.clone();
        SettingGroup::new()
            .title("Time and reminders")
            .item(
                SettingItem::new(
                    "Time zone",
                    SettingField::render(move |options, _, _| {
                        Combobox::new(&zone)
                            .w(px(240.))
                            .disabled(options.is_disabled())
                    }),
                )
                .description("Search an IANA time zone or choose the system time zone.")
                .disabled(disabled),
            )
            .item(
                SettingItem::new(
                    "Morning",
                    SettingField::render(move |options, _, _| {
                        TimeField::new(&morning)
                            .w(px(110.))
                            .disabled(options.is_disabled())
                    }),
                )
                .disabled(disabled),
            )
            .item(
                SettingItem::new(
                    "Evening",
                    SettingField::render(move |options, _, _| {
                        TimeField::new(&evening)
                            .w(px(110.))
                            .disabled(options.is_disabled())
                    }),
                )
                .disabled(disabled),
            )
    }

    // This Kit version has no Settings footer. Keep the standard Toolbar outside
    // the filtered pages, so Save and Discard stay reachable while searching.
    pub fn footer(view: &Entity<Self>, cx: &App) -> impl gpui::IntoElement {
        let (save, discard) = (view.clone(), view.clone());
        let state = view.read(cx);
        let dirty = state.initial != state.draft;
        let busy = state.busy();
        let saving = state.operation == Operation::Saving;
        let editable = state.editable();
        let error = state.error.clone();
        let toolbar = Toolbar::new("preference-actions")
            .content(
                Button::new("save-preferences")
                    .label(if saving {
                        "Saving…"
                    } else {
                        "Save preferences"
                    })
                    .disabled(busy || !editable)
                    .on_click(move |_, window, cx| {
                        save.update(cx, |this, cx| this.save(window, cx));
                    }),
            )
            .content(
                Button::new("discard-preferences")
                    .ghost()
                    .label("Discard changes")
                    .disabled(busy)
                    .on_click(move |_, window, cx| {
                        discard.update(cx, |this, cx| {
                            this.draft = this.initial.clone();
                            this.error.clone_from(&this.snapshot.error);
                            this.reset_fields(window, cx);
                            cx.emit(Event::Changed);
                        });
                    }),
            );
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when_some(error, |view, message| {
                view.child(Alert::error("preference-error", message))
            })
            .when(dirty || saving, |view| view.child(toolbar))
    }
}
