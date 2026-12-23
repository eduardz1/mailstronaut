//! The General page of Settings. Nothing changes until it is saved.

mod languages;
mod sections;
pub mod values;
mod writing;

use std::sync::Arc;

use gpui::component::{
    Disableable as _,
    button::Button,
    combobox::{ComboboxEvent, ComboboxState},
    searchable_list::SearchableVec,
    setting::{SelectIndex, SettingGroup, SettingItem},
    time_field::{HourCycle, TimeFieldEvent, TimeFieldState},
};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, SharedString, Subscription, Window,
};
use mailstronaut_config::{Account, source::Ownership};
use mailstronaut_spelling::installed;
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

use values::{SYSTEM_ZONE, Snapshot, Values};
use writing::{Destination, Operation, WriteRequest};

pub enum Event {
    Changed,
    Saved(u64),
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
    destination: Option<Destination>,
    morning: Entity<TimeFieldState>,
    evening: Entity<TimeFieldState>,
    zone: Entity<ComboboxState<SearchableVec<SharedString>>>,
    languages: Entity<languages::Languages>,
    /// The dictionaries on this computer.
    dictionaries: Vec<String>,
    _field_events: Vec<Subscription>,
}

impl EventEmitter<Event> for Preferences {}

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
                    if this.editable()
                        && !this.busy()
                        && let Some(draft) = &mut this.draft
                    {
                        let TimeFieldEvent::Change(time) = event;
                        let value = time.strftime("%H:%M").to_string();
                        if is_morning {
                            draft.morning = value;
                        } else {
                            draft.evening = value;
                        }
                        this.error = None;
                        cx.emit(Event::Changed);
                    }
                }),
            );
        }
        events.push(cx.subscribe(
            &zone,
            |this, _, event: &ComboboxEvent<SearchableVec<SharedString>>, cx| {
                if this.editable()
                    && !this.busy()
                    && let Some(draft) = &mut this.draft
                {
                    // This pin can reuse a filtered row index and skip Change.
                    // Confirm still supplies the actual selection on dismissal.
                    let (ComboboxEvent::Change(values) | ComboboxEvent::Confirm(values)) = event;
                    draft.zone = values
                        .first()
                        .filter(|value| value.as_ref() != SYSTEM_ZONE)
                        .map_or_else(String::new, ToString::to_string);
                    this.error = None;
                    cx.emit(Event::Changed);
                }
            },
        ));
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
            destination: None,
            morning,
            evening,
            zone,
            dictionaries: installed()
                .iter()
                .map(|dictionary| dictionary.name.clone())
                .collect(),
            _field_events: events,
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

    pub fn editable(&self) -> bool {
        self.snapshot.error.is_none()
            && self.snapshot.ownership == Ownership::AppOwned
            && self
                .snapshot
                .config
                .as_ref()
                .is_some_and(|config| !config.managed)
    }

    pub fn dirty(&self) -> bool {
        self.initial != self.draft
    }

    pub fn can_initialize(&self) -> bool {
        !self.busy()
            && self.snapshot.ownership == Ownership::Missing
            && self.snapshot.config.is_none()
            && self.snapshot.error.is_none()
    }

    pub fn preferred_account(&self) -> Option<&str> {
        match &self.destination {
            Some(Destination::Account(id)) => Some(id),
            _ => None,
        }
    }

    const fn prefers_setup(&self) -> bool {
        matches!(self.destination, Some(Destination::AddAccount))
    }

    pub fn page_after_reload(&self) -> SelectIndex {
        let page_ix = self.snapshot.config.as_ref().map_or(0, |config| {
            self.preferred_account()
                .and_then(|id| config.accounts.iter().position(|account| account.id == id))
                .map_or_else(
                    || {
                        if self.prefers_setup() && self.editable() {
                            config.accounts.len() + 1
                        } else {
                            0
                        }
                    },
                    |index| index + 1,
                )
        });
        SelectIndex {
            page_ix,
            group_ix: None,
        }
    }

    pub fn add_account(&mut self, account: Account, window: &Window, cx: &mut Context<Self>) {
        if self.dirty() {
            self.error =
                Some("Save or discard pending preferences before adding an account.".into());
            cx.emit(Event::Changed);
            return;
        }
        self.submit(WriteRequest::Account(Box::new(account)), window, cx);
    }

    pub fn setup(view: &Entity<Self>, cx: &App) -> SettingGroup {
        let state = view.read(cx);
        let disabled = !state.can_initialize();
        let creating = state.operation == Operation::Initializing;
        let editor = view.clone();
        SettingGroup::new().title("Get started")
            .description("Install your Home Manager declaration, or create an app-owned native Nix file and add accounts here.")
            .item(SettingItem::render(move |options, _, _| {
                let editor = editor.clone();
                Button::new("initialize-config")
                    .label(if creating { "Creating…" } else { "Create native configuration" })
                    .disabled(disabled || options.is_disabled())
                    .on_click(move |_, window, cx| editor.update(cx, |this, cx| this.submit(WriteRequest::Initialize, window, cx)))
            }).keywords(["create", "initialize", "setup", "configuration"]))
    }
}
