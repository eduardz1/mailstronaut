//! The main window.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    Disableable as _, Theme, ThemeMode,
    attachment::AttachmentActions,
    button::{Button, ButtonVariants as _},
    input::{InputEvent, InputState, TextareaState},
    list::{ListEvent, ListState},
    setting::SettingsState,
};
use gpui::{
    Anchor, AppContext as _, Context, Entity, FocusHandle, ParentElement as _, ScrollHandle,
    Subscription, Task, Window,
};
use mailstronaut_config::source;
use mailstronaut_core::{
    reminders::When,
    store::browse::{Scope, SearchFilter},
    store::folders::Folder,
    worker::{Handle, Worker},
};
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

use crate::conversation::Conversation;
use crate::mailbox::Rows;
pub use panes::{ANSWER, Folders, Layout, Opened};

mod arrivals;
mod attachments;
mod configuration;
mod deadlines;
mod demo;
mod entrance;
mod invitation;
mod keys;
mod layout;
mod listing;
mod move_picker;
mod older;
mod open;
mod opening;
mod panes;
mod parts;
mod places;
mod priority;
mod rail;
mod reader;
mod rules;
mod selection;
mod shift;
mod sync_view;
mod translate;
mod unfold;
mod unsubscribe;
mod warnings;
mod web_images;
mod writing;

pub use arrivals::PendingOpen;
use writing::Replying;

/// How long a queued move can be undone before the server is told about it.
const UNDO_GRACE: Duration = Duration::from_secs(8);

/// Returning to the window checks for mail, at most this often.
const ACTIVATION_WAKE_INTERVAL: Duration = Duration::from_secs(60);

gpui::actions!(
    mailstronaut,
    [
        #[derive(Eq)]
        /// Focus the mailbox search field.
        FocusSearch,
        #[derive(Eq)]
        /// Refresh the local mailbox cache without changing Seen state.
        RefreshCache,
        #[derive(Eq)]
        /// Toggle the standard GPUI Kit light/dark appearance.
        ToggleAppearance,
        #[derive(Eq)]
        /// Focus the read-only message text without opening a message.
        FocusReader,
        #[derive(Eq)]
        /// Focus the current message's web-link picker.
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
        /// Explicitly reload the Nix source.
        ReloadConfiguration,
        #[derive(Eq)]
        /// Export a validated snapshot from Settings.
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
        /// Move the open conversation to Junk, or out of it.
        Spam,
        #[derive(Eq)]
        /// Choose every conversation of the list.
        SelectAll,
        #[derive(Eq)]
        /// Show scheduled and overdue reminders.
        ShowReminders,
        #[derive(Eq)]
        /// Read the conversation listed after the open one.
        NextConversation,
        #[derive(Eq)]
        /// Read the conversation listed before the open one.
        PreviousConversation,
        #[derive(Eq)]
        /// Leave the current search and its filters.
        LeaveSearch
    ]
);

#[derive(Eq, PartialEq)]
enum View {
    Mail,
    Settings,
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
    /// Where Settings are, if they were opened for something on the first page.
    settings_place: Option<Entity<SettingsState>>,
    loading_config: bool,
    startup_error: Option<String>,
    pending_open: Option<PendingOpen>,
    view: View,
    account_access: crate::account_actions::Access,
    composer: Entity<crate::composer::Composer>,
    reminders: Entity<crate::reminders::Reminders>,
    account_views: Vec<Entity<crate::accounts::AccountPane>>,
    account_events: Vec<Subscription>,
    account_lifetime: CancellationToken,
    lifetime: CancellationToken,
    query_cancel: CancellationToken,
    read_gate: crate::read_gate::Gate,
    list: Entity<ListState<Rows>>,
    open: open::Open,
    /// The scroll position of the open conversation.
    page: ScrollHandle,
    /// The scroll position of the column beside the open message.
    facts: ScrollHandle,
    replying: Option<Replying>,
    move_picker: Option<move_picker::Picker>,
    text_reader: Entity<TextareaState>,
    html_reader: Entity<crate::html_reader::HtmlReader>,
    link_cancel: Option<CancellationToken>,
    preview_cancel: Option<CancellationToken>,
    previews: crate::attachment_portal::Previews,
    search: Entity<InputState>,
    filters: Entity<crate::search_filters::Filters>,
    filter: SearchFilter,
    status: String,
    found: String,
    query: String,
    query_generation: u64,
    entrance: entrance::Entrance,
    shift: shift::Shift,
    unfold: unfold::Unfold,
    parts: parts::Parts,
    written: parts::Written,
    demo: bool,
    theme_override: Option<ThemeMode>,
    sync_session: Entity<crate::mail_sync::Session>,
    /// Fuzzy search once the store is open; literal search answers until then.
    words: Option<crate::mail_search::MailSearch>,
    meaning: Option<crate::mail_semantic::Meaning>,
    indexes: crate::indexes::Indexes,
    desk: crate::assistant::Desk,
    faces: crate::faces::Faces,
    /// Senders and websites whose images are loaded without asking.
    image_sources: BTreeSet<String>,
    /// Messages whose way out of a mailing list was taken since the start.
    unsubscribed: HashSet<i64>,
    /// Shows pictures as they arrive.
    _faces: Task<()>,
    search_pause: Task<()>,
    /// Only while `priority.enabled` is set in the configuration.
    /// Mail is looked at for what needs attention.
    judges: bool,
    /// Refreshes the list when the first thing in the priority group expires.
    clock: Task<()>,
    /// How far back older mail has been fetched, by account and folder wire name. Absent
    /// means not yet asked for, and `None` means the beginning of the folder was reached.
    older_reached: HashMap<(String, String), Option<mailstronaut_core::sync::Position>>,
    /// The accepted configuration revision that owns the current history request.
    older_fetch: Option<u64>,
    announcer: Option<Arc<crate::mail_notify::Announcer>>,
    sync: sync_view::Status,
    move_warnings: BTreeMap<String, String>,
    /// Waits for the rule that is being written.
    rule_saved: Option<Subscription>,
    /// The accounts and folders of rules of which the reader knows that the folder is gone.
    known_missing: BTreeSet<(String, String)>,
    last_wake: Instant,
    subscriptions: Vec<Subscription>,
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

impl Workspace {
    #[expect(clippy::too_many_lines, reason = "Most of it is the list of fields.")]
    pub fn new(
        path: Option<PathBuf>,
        demo: bool,
        runtime: Arc<Runtime>,
        services: crate::Services,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::look::fit(window, cx);
        Theme::sync_system_appearance(Some(window), cx);
        Self::bind_keys(cx);
        // Messages about what just happened stay clear of Compose and of the open message's
        // own buttons, which are along the top.
        let notices = &mut Theme::global_mut(cx).notification;
        notices.placement = Anchor::BottomCenter;
        // Over the line of commands for several chosen conversations.
        notices.margins.bottom = gpui::px(60.);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search mail"));
        let filters = cx.new(|cx| crate::search_filters::Filters::new(window, cx));
        let text_reader = cx.new(|cx| TextareaState::new(window, cx));
        let page = ScrollHandle::new();
        let html_reader = cx.new(|cx| {
            crate::html_reader::HtmlReader::new(runtime.handle(), page.clone(), window, cx)
        });
        let rows = Self::rows(services.faces.clone(), cx);
        let list = cx.new(|cx| {
            ListState::new(rows, window, cx)
                .searchable(false)
                .multiple(true)
        });
        let follow_faces = Self::follow_faces(&services.faces, &list, window, cx);
        let conversation = Self::conversation(&runtime, cx);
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
        let reminders = cx.new(|cx| {
            crate::reminders::Reminders::new(runtime.clone(), services.reminders, window, cx)
        });
        let preferences = cx.new(|cx| {
            crate::preferences::Preferences::new(
                runtime.clone(),
                lifetime.child_token(),
                window,
                cx,
            )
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
            settings_place: None,
            loading_config: false,
            startup_error: None,
            pending_open: None,
            view: View::Mail,
            account_access,
            composer,
            reminders,
            account_views: Vec::new(),
            account_events: Vec::new(),
            account_lifetime: CancellationToken::new(),
            lifetime,
            query_cancel: CancellationToken::new(),
            read_gate,
            list,
            open: open::Open::new(0, conversation),
            page,
            facts: ScrollHandle::new(),
            replying: None,
            move_picker: None,
            text_reader,
            html_reader,
            link_cancel: None,
            preview_cancel: None,
            previews: services.previews,
            indexes: services.indexes,
            desk: services.desk,
            _faces: follow_faces,
            faces: services.faces,
            image_sources: BTreeSet::new(),
            unsubscribed: HashSet::new(),
            search,
            filters,
            filter: SearchFilter::default(),
            status: "Opening local mail…".into(),
            found: String::new(),
            query: String::new(),
            query_generation: 0,
            entrance: entrance::Entrance::new(),
            shift: shift::Shift::default(),
            unfold: unfold::Unfold::default(),
            parts: parts::Parts::new(cx),
            written: parts::Written::default(),
            demo,
            theme_override: None,
            sync_session: services.sync,
            words: None,
            meaning: None,
            search_pause: Task::ready(()),
            judges: false,
            clock: Task::ready(()),
            older_reached: HashMap::new(),
            older_fetch: None,
            announcer: None,
            sync: sync_view::Status::default(),
            move_warnings: BTreeMap::new(),
            rule_saved: None,
            known_missing: BTreeSet::new(),
            last_wake: Instant::now(),
            subscriptions: Vec::new(),
        };
        let subscriptions = this.subscribe(window, cx);
        this.subscriptions.extend(subscriptions);
        this.subscriptions.extend(this.follow_parts(cx));
        if demo {
            this.init_demo(window, cx);
        } else {
            this.load_configuration(window, cx);
        }
        this
    }

    /// An empty list whose rows do what the workspace does.
    fn rows(faces: crate::faces::Faces, cx: &Context<Self>) -> Rows {
        let workspace = cx.entity().downgrade();
        let show_all_workspace = workspace.clone();
        let load_workspace = workspace.clone();
        let open_workspace = workspace.clone();
        Rows {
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
            faces: Some(faces),
            ..Rows::default()
        }
    }

    /// Follow everything the window shows, and the window itself.
    fn subscribe(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Subscription> {
        let selection = self.list.read(cx).selection_events().clone();
        vec![
            cx.subscribe_in(&self.search, window, |this, _, event, window, cx| {
                this.search_typed(event, window, cx);
            }),
            cx.subscribe_in(&self.filters, window, |this, _, event, window, cx| {
                let crate::search_filters::Event::Applied(filter) = event;
                let unread = this.filter.unread;
                this.filter = SearchFilter {
                    unread,
                    ..filter.clone()
                };
                this.browse = crate::mailbox::Browse::default();
                this.clear_page(window, cx);
                this.refresh(window, cx);
            }),
            cx.subscribe_in(&self.list, window, |this, list, event, window, cx| {
                if let ListEvent::Confirm(index) = event
                    && let Some(row) = list.read(cx).delegate().row(*index).cloned()
                {
                    this.open(row, window, cx);
                }
            }),
            cx.subscribe_in(&selection, window, |this, _, _, window, cx| {
                this.selection_changed(window, cx);
            }),
            cx.subscribe_in(&self.html_reader, window, |this, _, event, window, cx| {
                this.html_event(event, window, cx);
            }),
            cx.subscribe_in(&self.composer, window, |this, _, event, window, cx| {
                this.composer_event(event, window, cx);
            }),
            cx.subscribe_in(&self.reminders, window, |this, _, event, window, cx| {
                if let crate::reminders::Event::Open(record) = event {
                    this.open_pending(PendingOpen::Reminder(record.clone()), window, cx);
                }
                cx.notify();
            }),
            cx.subscribe_in(
                &self.sync_session,
                window,
                |this, _, event: &crate::mail_sync::Event, window, cx| match event {
                    crate::mail_sync::Event::Sync(update) => {
                        this.sync_update(update.clone(), window, cx);
                    }
                    crate::mail_sync::Event::Attention => this.refresh_rows(window, cx),
                    crate::mail_sync::Event::Open(click) => {
                        this.open_pending(PendingOpen::Mail(click.clone()), window, cx);
                    }
                },
            ),
            cx.subscribe_in(&self.preferences, window, |this, _, event, window, cx| {
                if let crate::preferences::Event::Saved(revision) = event
                    && *revision == this.declaration.revision()
                {
                    this.load_configuration(window, cx);
                }
                cx.notify();
            }),
            cx.observe_window_activation(window, Self::activation_changed),
            cx.observe_window_bounds(window, |_, window, cx| crate::look::fit(window, cx)),
            cx.observe_window_appearance(window, |this, window, cx| {
                if this.theme_override.is_none() {
                    Theme::sync_system_appearance(Some(window), cx);
                    cx.notify();
                }
            }),
            // A focused control can leave the tree (a disabled pager button, a removed
            // thread list). Global bindings need the workspace back in the focus path.
            cx.on_focus_lost(window, |this, window, cx| window.focus(&this.focus, cx)),
        ]
    }

    fn conversation(runtime: &Arc<Runtime>, cx: &mut Context<Self>) -> Entity<Conversation> {
        let conversation = cx.new(|_| Conversation::new(runtime.clone()));
        cx.observe(&conversation, |this, changed, cx| {
            if this.open.conversation == changed {
                this.take_marks(cx);
            }
            cx.notify();
        })
        .detach();
        conversation
    }

    fn search_typed(&mut self, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::PressEnter { .. } => {
                self.search_pause = Task::ready(());
                self.refresh(window, cx);
            }
            // A query is cheap, but several keystrokes are still one search.
            InputEvent::Change => {
                if self.view != View::Mail {
                    self.show_inbox(window, cx);
                    self.search.update(cx, |input, cx| input.focus(window, cx));
                }
                self.search_pause = cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(SEARCH_PAUSE).await;
                    _ = this.update_in(cx, Self::refresh);
                });
            }
            _ => {}
        }
    }

    fn activation_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = window.is_window_active();
        self.read_gate.visibility(active && self.view == View::Mail);
        // A message opened while the window was away, such as from a notification, is
        // marked read now that it is in front, if its body had already loaded.
        self.mark_loaded(window, cx);
        self.sync_session
            .update(cx, |session, _| session.set_window_active(active));
        if active {
            self.reread_themes(window, cx);
        }
        if active && self.last_wake.elapsed() >= ACTIVATION_WAKE_INTERVAL {
            self.last_wake = Instant::now();
            self.sync_session.read(cx).wake_all();
        }
    }

    fn composer_event(
        &mut self,
        event: &crate::composer::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            crate::composer::Event::Closed(message) => {
                // Its copy for the Sent folder is waiting.
                self.sync_session.read(cx).wake_all();
                self.replying = None;
                if self.view == View::Compose {
                    self.navigate(self.scope.clone(), window, cx);
                } else {
                    self.list.update(cx, |list, cx| list.focus(window, cx));
                }
                self.say_sent(message.clone(), window, cx);
            }
            crate::composer::Event::Sent(message) => {
                self.sync_session.read(cx).wake_all();
                crate::notices::confirm(message.clone(), window, cx);
            }
            // The Drafts & outbox page shows it by itself.
            crate::composer::Event::NotSent(_) if self.view == View::Compose => {}
            crate::composer::Event::NotSent(reason) => {
                self.replying = None;
                Self::warn_not_sent(reason.clone(), window, cx);
            }
            crate::composer::Event::Expand => self.show_compose(cx),
            crate::composer::Event::Changed => {}
        }
        cx.notify();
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

    fn remind_open(&self, when: &When, window: &mut Window, cx: &mut Context<Self>) {
        let Some((account, id)) = self
            .open
            .row
            .as_ref()
            .map(|row| (row.account.clone(), row.id))
        else {
            return;
        };
        self.reminders.update(cx, |reminders, cx| {
            reminders.schedule(account, id, when, window, cx);
        });
    }
}

#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod speed;
