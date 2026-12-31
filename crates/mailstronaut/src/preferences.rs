//! The General page of Settings. Nothing changes until it is saved.

mod languages;
mod sections;
pub mod values;
mod writing;

use std::sync::Arc;

use gpui::component::{
    combobox::{ComboboxEvent, ComboboxState},
    searchable_list::SearchableVec,
    setting::{SelectIndex, SettingGroup},
    slider::{SliderEvent, SliderState},
    time_field::{HourCycle, TimeFieldEvent, TimeFieldState},
};
use gpui::{
    AppContext as _, Context, Entity, EventEmitter, SharedString, Styled as _, Subscription,
    Window, px,
};
use mailstronaut_config::{Account, source::Ownership};
use mailstronaut_spelling::installed;
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

use values::{SYSTEM_ZONE, Snapshot, Values};
use writing::{Operation, WriteRequest};

pub enum Event {
    Changed,
    Saved(u64),
}

#[derive(Eq, PartialEq)]
enum Page {
    Account(String),
    Keyboard,
}

pub struct Preferences {
    runtime: Arc<Runtime>,
    lifetime: CancellationToken,
    work: Option<CancellationToken>,
    snapshot: Snapshot,
    initial: Option<Values>,
    draft: Option<Values>,
    operation: Operation,
    error: Option<String>,
    last_reload: Option<i64>,
    generation: u64,
    /// The account which was added or changed last.
    pub saved_account: Option<String>,
    /// The page that was asked for, and how often one was.
    shown: (Option<Page>, u64),
    morning: Entity<TimeFieldState>,
    evening: Entity<TimeFieldState>,
    zone: Entity<ComboboxState<SearchableVec<SharedString>>>,
    /// Of the window, in percent.
    opacity: Entity<SliderState>,
    languages: Entity<languages::Languages>,
    /// The dictionaries on this computer.
    dictionaries: Vec<String>,
    _field_events: Vec<Subscription>,
}

impl EventEmitter<Event> for Preferences {}

/// A group of settings, no wider than one can follow from a name to its switch.
pub fn group() -> SettingGroup {
    SettingGroup::new().max_w(px(760.))
}

impl Preferences {
    pub fn new(
        runtime: Arc<Runtime>,
        lifetime: CancellationToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let morning = cx.new(|cx| TimeFieldState::new(window, cx).hour_cycle(HourCycle::H23));
        let evening = cx.new(|cx| TimeFieldState::new(window, cx).hour_cycle(HourCycle::H23));
        let mut zones = vec![SharedString::from(SYSTEM_ZONE)];
        zones.extend(
            chrono_tz::TZ_VARIANTS
                .iter()
                .map(|zone| SharedString::from(zone.name())),
        );
        let zone = cx.new(|cx| {
            ComboboxState::new(SearchableVec::new(zones), Vec::new(), window, cx).searchable(true)
        });
        let mut events = Vec::new();
        for (field, is_morning) in [(&morning, true), (&evening, false)] {
            events.push(
                cx.subscribe(field, move |this, _, event: &TimeFieldEvent, cx| {
                    let TimeFieldEvent::Change(time) = event;
                    let value = time.strftime("%H:%M").to_string();
                    let field = |draft: &mut Values| {
                        if is_morning {
                            draft.morning = value;
                        } else {
                            draft.evening = value;
                        }
                    };
                    this.edit(field, cx);
                }),
            );
        }
        events.push(cx.subscribe(
            &zone,
            |this, _, event: &ComboboxEvent<SearchableVec<SharedString>>, cx| {
                // This pin can reuse a filtered row index and skip Change.
                // Confirm still supplies the actual selection on dismissal.
                let (ComboboxEvent::Change(values) | ComboboxEvent::Confirm(values)) = event;
                let zone = values
                    .first()
                    .filter(|value| value.as_ref() != SYSTEM_ZONE)
                    .map_or_else(String::new, ToString::to_string);
                this.edit(|draft| draft.zone = zone, cx);
            },
        ));
        let opacity = cx.new(|_| SliderState::new());
        events.push(cx.subscribe(&opacity, |this, _, event: &SliderEvent, cx| {
            let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
            this.edit(|draft| draft.opacity = value.start().into(), cx);
        }));
        let languages = cx.new(|_| languages::Languages::new(runtime.handle().clone()));
        // Its progress is shown on this page.
        events.push(cx.observe(&languages, |_, _, cx| cx.emit(Event::Changed)));
        Self {
            runtime,
            languages,
            lifetime,
            work: None,
            snapshot: Snapshot {
                path: None,
                config: None,
                revision: 0,
                ownership: Ownership::Unavailable,
                error: None,
            },
            initial: None,
            draft: None,
            operation: Operation::Idle,
            error: None,
            last_reload: None,
            generation: 0,
            saved_account: None,
            shown: (None, 0),
            morning,
            evening,
            zone,
            opacity,
            dictionaries: installed()
                .iter()
                .map(|dictionary| dictionary.name.clone())
                .collect(),
            _field_events: events,
        }
    }

    /// Change what will be saved.
    fn edit(&mut self, change: impl FnOnce(&mut Values), cx: &mut Context<Self>) {
        if self.editable()
            && !self.busy()
            && let Some(draft) = &mut self.draft
        {
            change(draft);
            self.error = None;
            cx.emit(Event::Changed);
        }
    }

    pub fn configure(&mut self, snapshot: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(work) = self.work.take() {
            work.cancel();
        }
        self.generation = self.generation.wrapping_add(1);
        self.operation = Operation::Idle;
        self.last_reload = Some(chrono::Utc::now().timestamp());
        self.error = snapshot.error.clone();
        if snapshot.error.is_none() || self.initial.is_none() {
            self.initial = snapshot.config.as_deref().map(Values::from_config);
            self.draft = self.initial.clone();
        }
        // The pages of Settings are kept by their place, which is another one with other accounts.
        if !snapshot.names().eq(self.snapshot.names()) {
            self.shown.1 += 1;
        }
        self.snapshot = snapshot;
        self.reset_fields(window, cx);
        cx.emit(Event::Changed);
    }

    fn reset_fields(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else {
            return;
        };
        for (field, value) in [
            (&self.morning, &draft.morning),
            (&self.evening, &draft.evening),
        ] {
            if let Some(time) = chrono::NaiveTime::parse_from_str(value, "%H:%M")
                .ok()
                .and_then(crate::civil::time)
            {
                field.update(cx, |field, cx| field.set_time(time, window, cx));
            }
        }
        let zone = if draft.zone.is_empty() {
            SYSTEM_ZONE
        } else {
            &draft.zone
        };
        self.zone.update(cx, |field, cx| {
            field.set_selected_values(&[SharedString::from(zone.to_owned())], window, cx);
        });
        #[expect(clippy::cast_possible_truncation, reason = "It is a percentage.")]
        let opacity = draft.opacity as f32;
        self.opacity
            .update(cx, |field, cx| field.set_value(opacity, window, cx));
    }

    pub fn loading(&mut self, cx: &mut Context<Self>) {
        self.operation = Operation::Loading;
        self.error = None;
        cx.emit(Event::Changed);
    }

    pub fn failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.operation = Operation::Idle;
        self.snapshot.ownership = Ownership::Unavailable;
        self.snapshot.error = Some(error.clone());
        self.error = Some(error);
        self.last_reload = Some(chrono::Utc::now().timestamp());
        cx.emit(Event::Changed);
    }

    pub fn busy(&self) -> bool {
        self.operation != Operation::Idle
    }

    /// Why the file could not be read or changed, for whoever asked for the change and tells it
    /// there.
    pub fn take_error(&mut self) -> Option<String> {
        let error = self.error.take();
        self.error.clone_from(&self.snapshot.error);
        error
    }

    pub fn editable(&self) -> bool {
        self.snapshot.error.is_none()
            && self.snapshot.ownership == Ownership::AppOwned
            && self
                .snapshot
                .config
                .as_ref()
                .is_some_and(|config| !config.managed)
    }

    pub fn takes_accounts(&self) -> bool {
        self.editable() || self.unwritten()
    }

    /// Whether there is no account yet, and nothing in the way of the first.
    pub fn first_account(&self) -> bool {
        let config = self.snapshot.config.as_ref();
        config.is_none_or(|config| config.accounts.is_empty()) && self.takes_accounts()
    }

    pub fn dirty(&self) -> bool {
        self.initial != self.draft
    }

    /// Nothing is configured yet: the first account begins the file.
    pub fn unwritten(&self) -> bool {
        self.snapshot.ownership == Ownership::Missing
            && self.snapshot.config.is_none()
            && self.snapshot.error.is_none()
    }

    /// Open Settings at the page of this account.
    pub fn show_account(&mut self, id: String) {
        self.shown = (Some(Page::Account(id)), self.shown.1 + 1);
    }

    /// Open Settings at the shortcuts.
    pub fn show_keyboard(&mut self) {
        self.shown = (Some(Page::Keyboard), self.shown.1 + 1);
    }

    /// Changes when Settings should turn to `first_page` again.
    pub const fn times_shown(&self) -> u64 {
        self.shown.1
    }

    /// The page of an account which was asked for, or was just added or changed; to begin with,
    /// the one to add it.
    pub fn first_page(&self) -> SelectIndex {
        let config = self.snapshot.config.as_ref();
        let accounts = config.map_or(&[][..], |config| &config.accounts);
        let account = match &self.shown.0 {
            Some(Page::Account(id)) => Some(id),
            _ => self.saved_account.as_ref(),
        };
        let page_ix = if self.shown.0 == Some(Page::Keyboard) {
            // After General, the accounts and the one to add another.
            accounts.len() + 2
        } else {
            account
                .and_then(|id| accounts.iter().position(|account| account.id == *id))
                .map_or_else(|| usize::from(self.unwritten()), |index| index + 1)
        };
        SelectIndex {
            page_ix,
            group_ix: None,
        }
    }

    pub fn add_account(&mut self, account: Account, window: &Window, cx: &mut Context<Self>) {
        if self.dirty() {
            self.error = Some("Save or discard your other changes first.".into());
            cx.emit(Event::Changed);
            return;
        }
        self.submit(WriteRequest::Account(Box::new(account)), window, cx);
    }
}
