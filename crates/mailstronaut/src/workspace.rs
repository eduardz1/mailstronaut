//! GPUI Kit mailbox workspace. Mail and storage remain toolkit-independent.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, Theme, ThemeMode,
    WindowExt as _,
    attachment::AttachmentActions,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
    input::{Input, InputEvent, InputState, TextareaState},
    list::{List, ListEvent, ListState},
    notification::{Notification, NotificationDelivery},
    popover::Popover,
    resizable::{h_resizable, resizable_panel},
};
use gpui::{
    Anchor, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, Styled as _, Subscription, Task, Window,
    div, prelude::FluentBuilder as _, px,
};
use mailstronaut_config::source;
use mailstronaut_core::{
    reminders::When,
    store::browse::{Scope, SearchFilter},
    store::mailbox::Folder,
    worker::{Handle, Worker},
};
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

use crate::conversation::Conversation;
use crate::mailbox::{Row, Rows};
pub use panes::Panes;

mod arrivals;
mod configuration;
mod keys;
mod listing;
mod older;
mod opening;
mod places;
mod priority;
mod saving;
mod warnings;
mod writing;

pub use arrivals::PendingOpen;
use opening::WebImages;
use writing::Replying;
mod attachment_open;
mod deadlines;
mod invitation;
mod move_picker;
mod panes;
mod reader;
mod selection;
mod sync_view;
mod translate;

/// How long a queued move can be undone before the server is told about it.
const UNDO_GRACE: Duration = Duration::from_secs(8);

/// Returning to the window checks for mail, at most this often.
const ACTIVATION_WAKE_INTERVAL: Duration = Duration::from_secs(60);

gpui::actions!(
    mailstronaut,
    [
        #[derive(Eq)]
        /// Focus the native mailbox search field.
        FocusSearch,
        #[derive(Eq)]
        /// Refresh the local mailbox cache without changing Seen state.
        RefreshCache,
        #[derive(Eq)]
        /// Toggle the standard GPUI Kit light/dark appearance.
        ToggleAppearance,
        #[derive(Eq)]
        /// Focus the native read-only message text without opening a message.
        FocusReader,
        #[derive(Eq)]
        /// Focus the current message's native web-link picker.
        FocusLinks,
        #[derive(Eq)]
        /// Focus the message list without opening its selection.
        FocusMessages,
        #[derive(Eq)]
        /// Display configured accounts without starting network work.
        ShowAccounts,
        #[derive(Eq)]
        /// Return to the inbox without opening any message.
        ShowInbox,
        #[derive(Eq)]
        /// Explicitly reload the canonical native Nix source.
        ReloadConfiguration,
        #[derive(Eq)]
        /// Export a validated native snapshot from Settings.
        ExportConfiguration,
        #[derive(Eq)]
        /// Start a new local draft.
        ComposeMessage,
        #[derive(Eq)]
        /// Show saved drafts and the outbox.
        ShowDrafts,
        #[derive(Eq)]
        /// Prepare a reply to the open original.
        Reply,
        #[derive(Eq)]
        /// Prepare a reply to every visible recipient of the open original.
        ReplyAll,
        #[derive(Eq)]
        /// Prepare a plain-text forward of the open original.
        Forward,
        #[derive(Eq)]
        /// Toggle the open original between read and unread.
        ToggleRead,
        #[derive(Eq)]
        /// Toggle the star on the open original.
        ToggleStar,
        #[derive(Eq)]
        /// Read the open message in another language, or as its sender wrote it.
        Translate,
        #[derive(Eq)]
        /// Move the open conversation to the account's archive.
        Archive,
        #[derive(Eq)]
        /// Move the open conversation to the account's trash.
        Trash,
        #[derive(Eq)]
        /// Show scheduled and overdue reminders.
        ShowReminders,
        #[derive(Eq)]
        /// Leave the current search and its filters.
        LeaveSearch
    ]
);

#[derive(Eq, PartialEq)]
enum View {
    Inbox,
    Accounts,
    Compose,
    Reminders,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ReaderMode {
    Text,
    Html,
}

pub struct Workspace {
    focus: FocusHandle,
    link_focus: FocusHandle,
    runtime: Arc<Runtime>,
    owner: Option<Arc<Worker>>,
    shared_store: crate::SharedStore,
    accounts: Vec<String>,
    folders: Vec<Folder>,
    /// Unread messages by folder ID, from the same read as `folders`.
    unread: HashMap<i64, usize>,
    scope: Scope,
    browse: crate::mailbox::Browse,
    declaration: source::Runtime,
    config_path: Option<PathBuf>,
    preferences: Entity<crate::preferences::Preferences>,
    onboarding: Entity<crate::onboarding::Onboarding>,
    _preference_events: Subscription,
    loading_config: bool,
    startup_error: Option<String>,
    pending_open: Option<PendingOpen>,
    view: View,
    account_access: crate::account_actions::Access,
    composer: Entity<crate::composer::Composer>,
    _composer_events: Subscription,
    reminders: Entity<crate::reminders::Reminders>,
    _reminder_events: Subscription,
    account_views: Vec<Entity<crate::accounts::AccountPane>>,
    account_events: Vec<Subscription>,
    account_lifetime: CancellationToken,
    lifetime: CancellationToken,
    query_cancel: CancellationToken,
    read_gate: crate::read_gate::Gate,
    list: Entity<ListState<Rows>>,
    _list_events: Subscription,
    _list_selection: Subscription,
    conversation: Entity<Conversation>,
    _conversation_changes: Subscription,
    /// The scroll position of the open conversation.
    page: ScrollHandle,
    replying: Option<Replying>,
    selected: Option<Row>,
    move_picker: Option<move_picker::Picker>,
    body: String,
    text_reader: Entity<TextareaState>,
    reader_mode: ReaderMode,
    html_reader: Entity<crate::html_reader::HtmlReader>,
    _html_events: Subscription,
    opened_message: Option<Arc<mailstronaut_core::mime::Projection>>,
    /// What the opened message left on the server, if it is too large to keep.
    opened_omitted: Option<mailstronaut_core::outline::Omitted>,
    /// Why the opened message was or was not flagged, if it has been analyzed.
    opened_analysis: Option<mailstronaut_priority::Analysis>,
    /// The meeting the open message is about.
    meeting: Option<invitation::Meeting>,
    corrected_deadline: Option<mailstronaut_core::store::analysis::DeadlineCorrection>,
    /// The opening whose message could not be formatted, and is plain text instead.
    unformatted: Option<u64>,
    reading: translate::Reading,
    headers_open: bool,
    link_cancel: Option<CancellationToken>,
    preview_cancel: Option<CancellationToken>,
    web_images: WebImages,
    previews: crate::attachment_portal::Previews,
    search: Entity<InputState>,
    filters: Entity<crate::search_filters::Filters>,
    filter: SearchFilter,
    _filter_events: Subscription,
    status: String,
    query: String,
    query_generation: u64,
    reading_generation: u64,
    demo: bool,
    _search_events: Subscription,
    _activation: Subscription,
    _appearance: Subscription,
    _focus_lost: Subscription,
    theme_override: Option<ThemeMode>,
    sync_session: Entity<crate::mail_sync::Session>,
    _sync_events: Subscription,
    /// Fuzzy search once the store is open; literal search answers until then.
    fuzzy: Option<crate::mail_search::MailSearch>,
    meaning: Option<crate::mail_semantic::Meaning>,
    indexes: crate::indexes::Indexes,
    desk: crate::assistant::Desk,
    faces: crate::faces::Faces,
    /// Shows pictures as they arrive.
    _faces: Task<()>,
    search_pause: Task<()>,
    /// Only while `priority.enabled` is set in the configuration.
    priority: Option<crate::mail_priority::PriorityEngine>,
    /// Refreshes the list when the first thing in the priority group expires.
    priority_expiry: Task<()>,
    /// How far back older mail has been fetched, by account and folder wire name. Absent
    /// means not yet asked for, and `None` means the beginning of the folder was reached.
    older_reached: HashMap<(String, String), Option<mailstronaut_core::sync::Position>>,
    /// The accepted configuration revision that owns the current history request.
    older_fetch: Option<u64>,
    announcer: Option<Arc<crate::mail_notify::Announcer>>,
    sync: sync_view::Status,
    move_warnings: BTreeMap<String, String>,
    last_wake: Instant,
}

impl Drop for Workspace {
    fn drop(&mut self) {
        if let Some(announcer) = &self.announcer {
            announcer.set_window_active(false);
        }
        self.lifetime.cancel();
        self.account_lifetime.cancel();
        self.query_cancel.cancel();
    }
}

const SEARCH_PAUSE: Duration = Duration::from_millis(200);

/// A passing message about what the reader did, one at a time.
struct ReaderNotice;

/// Say something that passes in the corner. On the page it would push the message away from
/// the pointer.
fn say(notice: impl Into<gpui::SharedString>, window: &mut Window, cx: &mut App) {
    window.push_notification(
        Notification::new()
            .id::<ReaderNotice>()
            .message(notice)
            .delivery(NotificationDelivery::InApp),
        cx,
    );
}

impl Workspace {
    #[expect(
        clippy::too_many_lines,
        reason = "Construct native entities and their subscriptions together before initializing the workspace that owns them."
    )]
    pub fn new(
        path: Option<PathBuf>,
        demo: bool,
        runtime: Arc<Runtime>,
        services: crate::Services,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Theme::sync_system_appearance(Some(window), cx);
        Self::bind_keys(cx);
        // Messages about what just happened stay clear of Compose and of the open message's
        // own buttons, which are along the top.
        Theme::global_mut(cx).notification.placement = Anchor::BottomCenter;
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search mail"));
        let filters = cx.new(|cx| crate::search_filters::Filters::new(window, cx));
        let filter_events = cx.subscribe_in(&filters, window, |this, _, event, window, cx| {
            let crate::search_filters::Event::Applied(filter) = event;
            this.filter = filter.clone();
            this.browse = crate::mailbox::Browse::default();
            this.clear_page(window, cx);
            this.refresh(window, cx);
        });
        let text_reader = cx.new(|cx| TextareaState::new(window, cx));
        let page = ScrollHandle::new();
        let html_reader = cx.new(|cx| {
            crate::html_reader::HtmlReader::new(runtime.handle(), page.clone(), window, cx)
        });
        let html_events = cx.subscribe_in(&html_reader, window, |this, _, event, window, cx| {
            this.html_event(event, window, cx);
        });
        let events = cx.subscribe_in(&search, window, |this, _, event, window, cx| {
            match event {
                InputEvent::PressEnter { .. } => {
                    this.search_pause = Task::ready(());
                    this.refresh(window, cx);
                }
                // A query is cheap, but several keystrokes are still one search.
                InputEvent::Change => {
                    if this.view != View::Inbox {
                        this.show_inbox(window, cx);
                        this.search.update(cx, |input, cx| input.focus(window, cx));
                    }
                    this.search_pause = cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(SEARCH_PAUSE).await;
                        _ = this.update_in(cx, Self::refresh);
                    });
                }
                _ => {}
            }
        });
        let workspace = cx.entity().downgrade();
        let show_all_workspace = workspace.clone();
        let load_workspace = workspace.clone();
        let open_workspace = workspace.clone();
        let rows = Rows {
            on_dismiss: Some(Rc::new(move |message, window, cx| {
                _ = workspace.update(cx, |this, cx| this.dismiss_priority(message, window, cx));
            })),
            on_show_all: Some(Rc::new(move |window, cx| {
                _ = show_all_workspace.update(cx, |this, cx| this.show_all_priority(window, cx));
            })),
            on_load_more: Some(Rc::new(move |window, cx| {
                _ = load_workspace.update(cx, |this, cx| this.load_more_rows(window, cx));
            })),
            on_open: Some(Rc::new(move |row, window, cx| {
                _ = open_workspace.update(cx, |this, cx| this.open(row.clone(), window, cx));
            })),
            faces: Some(services.faces.clone()),
            ..Rows::default()
        };
        let list = cx.new(|cx| {
            ListState::new(rows, window, cx)
                .searchable(false)
                .multiple(true)
        });
        let follow_faces = Self::follow_faces(&services.faces, &list, window, cx);
        let selection = list.read(cx).selection_events().clone();
        let list_selection = cx.subscribe_in(&selection, window, |this, _, _, window, cx| {
            this.selection_changed(window, cx);
        });
        let list_events = cx.subscribe_in(&list, window, |this, list, event, window, cx| {
            if let ListEvent::Confirm(index) = event
                && let Some(row) = list.read(cx).delegate().row(*index).cloned()
            {
                this.open(row, window, cx);
            }
        });
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            this.read_gate
                .visibility(window.is_window_active() && this.view == View::Inbox);
            // A message opened while the window was away, such as from a notification, is
            // marked read now that it is in front, if its body had already loaded.
            this.mark_loaded(window, cx);
            this.sync_session.update(cx, |session, _| {
                session.set_window_active(window.is_window_active());
            });
            if window.is_window_active() && this.last_wake.elapsed() >= ACTIVATION_WAKE_INTERVAL {
                this.last_wake = Instant::now();
                this.sync_session.read(cx).wake_all();
            }
        });
        let conversation = cx.new(|_| Conversation::new(runtime.clone()));
        let conversation_changes = cx.observe(&conversation, |_, _, cx| cx.notify());
        let appearance = cx.observe_window_appearance(window, |this, window, cx| {
            if this.theme_override.is_none() {
                Theme::sync_system_appearance(Some(window), cx);
                cx.notify();
            }
        });
        // A focused control can leave the tree (a disabled pager button, a retired
        // thread list). Global bindings need the workspace back in the focus path.
        let focus_lost = cx.on_focus_lost(window, |this, window, cx| {
            window.focus(&this.focus, cx);
        });
        let mut read_gate = crate::read_gate::Gate::default();
        read_gate.visibility(window.is_window_active());
        let lifetime = CancellationToken::new();
        let account_access = services.sync.read(cx).access();
        let composer = cx.new(|cx| {
            crate::composer::Composer::new(
                runtime.clone(),
                account_access.clone(),
                lifetime.child_token(),
                window,
                cx,
            )
        });
        let composer_events = cx.subscribe_in(&composer, window, |this, _, event, window, cx| {
            match event {
                crate::composer::Event::Closed(message) => {
                    window.push_notification(
                        Notification::success(message.clone())
                            .delivery(NotificationDelivery::InApp),
                        cx,
                    );
                    this.replying = None;
                    if this.view == View::Compose {
                        this.navigate(this.scope.clone(), window, cx);
                    }
                }
                // The Drafts & outbox page shows it by itself.
                crate::composer::Event::NotSent(_) if this.view == View::Compose => {}
                crate::composer::Event::NotSent(reason) => {
                    this.replying = None;
                    Self::warn_not_sent(reason.clone(), window, cx);
                }
                crate::composer::Event::Expand => this.show_compose(cx),
                crate::composer::Event::Changed => {}
            }
            cx.notify();
        });
        let reminders = cx.new(|cx| {
            crate::reminders::Reminders::new(
                runtime.clone(),
                lifetime.child_token(),
                services.reminders,
                window,
                cx,
            )
        });
        let reminder_events = cx.subscribe_in(&reminders, window, |this, _, event, window, cx| {
            if let crate::reminders::Event::Open(record) = event {
                this.open_notification(PendingOpen::Reminder(record.clone()), window, cx);
            }
            cx.notify();
        });
        let sync_events = cx.subscribe_in(
            &services.sync,
            window,
            |this, _, event: &crate::mail_sync::Event, window, cx| match event {
                crate::mail_sync::Event::Sync(update) => {
                    this.sync_update(update.clone(), window, cx);
                }
                crate::mail_sync::Event::Open(click) => {
                    this.open_notification(PendingOpen::Mail(click.clone()), window, cx);
                }
            },
        );
        let preferences = cx.new(|cx| {
            crate::preferences::Preferences::new(
                runtime.clone(),
                lifetime.child_token(),
                window,
                cx,
            )
        });
        let preference_events =
            cx.subscribe_in(&preferences, window, |this, _, event, window, cx| {
                if let crate::preferences::Event::Saved(revision) = event
                    && *revision == this.declaration.revision()
                {
                    this.load_configuration(window, cx);
                }
                cx.notify();
            });
        let onboarding =
            cx.new(|cx| crate::onboarding::Onboarding::new(preferences.clone(), window, cx));
        let mut this = Self {
            focus,
            link_focus: cx.focus_handle(),
            runtime,
            owner: services.store.get().cloned(),
            shared_store: services.store,
            accounts: Vec::new(),
            folders: Vec::new(),
            unread: HashMap::new(),
            scope: Scope::Inbox,
            browse: crate::mailbox::Browse::default(),
            declaration: source::Runtime::default(),
            config_path: path,
            preferences,
            onboarding,
            _preference_events: preference_events,
            loading_config: false,
            startup_error: None,
            pending_open: None,
            view: View::Inbox,
            account_access,
            composer,
            _composer_events: composer_events,
            reminders,
            _reminder_events: reminder_events,
            account_views: Vec::new(),
            account_events: Vec::new(),
            account_lifetime: CancellationToken::new(),
            lifetime,
            query_cancel: CancellationToken::new(),
            read_gate,
            list,
            _list_events: list_events,
            _list_selection: list_selection,
            conversation,
            _conversation_changes: conversation_changes,
            page,
            replying: None,
            selected: None,
            move_picker: None,
            body: String::new(),
            text_reader,
            reader_mode: if demo {
                ReaderMode::Html
            } else {
                ReaderMode::Text
            },
            html_reader,
            _html_events: html_events,
            opened_message: None,
            opened_omitted: None,
            opened_analysis: None,
            meeting: None,
            corrected_deadline: None,
            unformatted: None,
            reading: translate::Reading::default(),
            headers_open: false,
            link_cancel: None,
            preview_cancel: None,
            web_images: WebImages::Left,
            previews: services.previews,
            indexes: services.indexes,
            desk: services.desk,
            _faces: follow_faces,
            faces: services.faces,
            search,
            filters,
            filter: SearchFilter::default(),
            _filter_events: filter_events,
            status: "Opening local mail…".into(),
            query: String::new(),
            query_generation: 0,
            reading_generation: 0,
            demo,
            _search_events: events,
            _activation: activation,
            _appearance: appearance,
            _focus_lost: focus_lost,
            theme_override: None,
            sync_session: services.sync,
            _sync_events: sync_events,
            fuzzy: None,
            meaning: None,
            search_pause: Task::ready(()),
            priority: None,
            priority_expiry: Task::ready(()),
            older_reached: HashMap::new(),
            older_fetch: None,
            announcer: None,
            sync: sync_view::Status::default(),
            move_warnings: BTreeMap::new(),
            last_wake: Instant::now(),
        };
        if demo {
            this.init_demo(window, cx);
        } else {
            this.load_configuration(window, cx);
        }
        this
    }

    fn init_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status = "Synthetic preview · no accounts or network".into();
        let rows: Vec<_> = [
            (
                "The Mailstronaut team",
                "Welcome aboard",
                "A native space for your mail.",
            ),
            (
                "Doctoral school",
                "Réinscription en doctorat",
                "Synthetic example, no personal data.",
            ),
            (
                "Design notes",
                "A calmer inbox",
                "Built with standard GPUI Kit components.",
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(id, (sender, subject, preview))| Row {
            account: "Demo".into(),
            id: i64::try_from(id).unwrap_or_default(),
            conversation: None,
            sender: sender.into(),
            address: None,
            recipients: None,
            subject: subject.into(),
            preview: preview.into(),
            unread: 1,
            messages: 1,
            received_at: 1_700_000_000,
            seen: false,
            starred: false,
            files: false,
            expires_at: None,
        })
        .collect();
        if let Some(row) = rows.first().cloned() {
            self.open(row, window, cx);
        }
        self.list.update(cx, |list, cx| {
            crate::mailbox::replace(list, rows, window, cx);
        });
    }

    fn handle(&self) -> Option<Handle> {
        self.owner.as_ref().map(|owner| owner.handle())
    }

    #[cfg(test)]
    pub(crate) fn uses_owner(&self, owner: &Arc<Worker>) -> bool {
        self.owner
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, owner))
    }
}

impl Workspace {
    fn remind_open(&self, when: &When, window: &mut Window, cx: &mut Context<Self>) {
        let Some((account, id)) = self
            .selected
            .as_ref()
            .map(|row| (row.account.clone(), row.id))
        else {
            return;
        };
        self.reminders.update(cx, |reminders, cx| {
            reminders.schedule(account, id, when, window, cx);
        });
    }

    fn shown(&self, panes: Panes, cx: &Context<Self>) -> gpui::AnyElement {
        match self.view {
            View::Accounts => self.account_settings(cx).into_any_element(),
            View::Inbox => self.mailbox(panes, cx).into_any_element(),
            View::Compose => self.composer.clone().into_any_element(),
            View::Reminders => self.reminders.clone().into_any_element(),
        }
    }

    fn mailbox(&self, panes: Panes, cx: &Context<Self>) -> impl IntoElement {
        if let Some(error) = &self.startup_error {
            return Empty::new()
                .size_full()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("Local mail unavailable"))
                        .description(EmptyDescription::new().child(error.clone())),
                )
                .content(
                    EmptyContent::new().child(
                        Button::new("retry-mail-store")
                            .label("Retry")
                            .accessibility_label("Retry opening local mail")
                            .loading(self.loading_config)
                            .disabled(self.loading_config || self.preferences.read(cx).busy())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.load_configuration(window, cx);
                            })),
                    ),
                )
                .into_any_element();
        }
        if self.covers_list(panes, cx) {
            return self.reader(panes, cx);
        }
        if panes == Panes::One {
            return self.message_list(cx).into_any_element();
        }
        h_resizable("mail-panes")
            .child(
                resizable_panel()
                    .size(px(380.))
                    .size_range(px(280.)..px(640.))
                    .fixed()
                    .child(self.message_list(cx)),
            )
            .child(resizable_panel().child(self.reader(panes, cx)))
            .into_any_element()
    }

    fn top_bar(&self, panes: Panes, cx: &Context<Self>) -> impl IntoElement {
        let filters = self.filters.clone();
        let row = div()
            .size_full()
            .flex()
            .items_center()
            .gap_2()
            .pr_2()
            .when(panes != Panes::Three, |row| {
                row.child(self.places_button(cx))
            })
            .child(
                Button::new("compose")
                    .primary()
                    .icon(AssetIcon::SquarePen)
                    .accessibility_label("Compose")
                    .when(panes != Panes::One, |button| button.label("Compose"))
                    // As wide as the folders below it.
                    .when(panes == Panes::Three, |button| button.w(px(186.)))
                    .tooltip("Compose · Ctrl+N")
                    .disabled(self.accounts.is_empty() || !self.composer.read(cx).has_store())
                    .on_click(cx.listener(|this, _, window, cx| this.compose(window, cx))),
            )
            .child(
                div()
                    .id("mail-search")
                    .flex_1()
                    .min_w_0()
                    .max_w(px(640.))
                    .when(panes == Panes::Three, gpui::Styled::pl_3)
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Input::new(&self.search)
                            .cleanable(true)
                            .prefix(gpui::component::Icon::new(IconName::Search).small()),
                    ),
            )
            .child(
                Popover::new("mail-search-filters")
                    .trigger(
                        Button::new("search-filters")
                            .ghost()
                            .icon(AssetIcon::ListFilter)
                            .selected(!self.filter.is_empty())
                            .when(!self.filter.is_empty(), |button| button.label("Filtered"))
                            .tooltip("Search filters")
                            .accessibility_label("Search filters"),
                    )
                    .content(move |_, _, _| filters.clone()),
            )
            .child(div().flex_1())
            .child(
                Button::new("refresh")
                    .ghost()
                    .icon(AssetIcon::RefreshCw)
                    .accessibility_label("Check for mail")
                    .tooltip("Check for mail · Ctrl+R")
                    .loading(self.sync.requested)
                    .on_click(cx.listener(|this, _, window, cx| this.sync_now(window, cx))),
            )
            .child(
                Button::new("appearance")
                    .ghost()
                    .icon(AssetIcon::SunMoon)
                    .accessibility_label("Toggle light and dark appearance")
                    .tooltip("Toggle appearance · Ctrl+Shift+D")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_appearance(window, cx);
                    })),
            );
        gpui::component::TitleBar::new().h(px(52.)).child(row)
    }

    fn message_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let loading = self.list.read(cx).delegate().loading;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.sync_alert(cx))
            .child(self.permanent_move_alert(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(List::new(&self.list).size_full()),
            )
            .when(!self.browse.more && self.can_fetch_older(), |view| {
                view.child(
                    Button::new("fetch-older-mail")
                        .ghost()
                        .label("Fetch older mail")
                        .loading(self.older_fetch.is_some())
                        .disabled(loading || self.older_fetch.is_some())
                        .on_click(cx.listener(|this, _, window, cx| this.fetch_older(window, cx))),
                )
            })
            // Above the list it would push the next row to choose away from the pointer.
            .children(self.choice_bar(cx))
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let foreground = cx.theme().foreground;
        let panes = Panes::of(window);
        let page = self.shown(panes, cx);
        Self::with_actions(div(), cx)
            .size_full()
            .key_context("Mailstronaut")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .bg(background)
            .text_color(foreground)
            .child(self.top_bar(panes, cx))
            .child(div().flex_1().min_h_0().map(|view| {
                if panes != Panes::Three {
                    return view.child(page);
                }
                view.child(
                    h_resizable("workspace-panes")
                        .child(
                            resizable_panel()
                                .size(px(210.))
                                .size_range(px(190.)..px(320.))
                                .fixed()
                                .child(self.sidebar(window, cx)),
                        )
                        .child(resizable_panel().child(page)),
                )
            }))
            // The composer says what became of the draft in a line of its own.
            .when(self.view != View::Compose, |view| {
                view.child(self.status_line(cx))
            })
    }
}

#[cfg(test)]
mod search_tests;
