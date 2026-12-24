//! Writing a message.

mod draft;
pub mod files;
mod format;
mod lists;
mod recipients;
pub mod sending;
mod spelling;
mod translate;
mod view;

use std::{sync::Arc, time::Duration};

use gpui::component::{
    ActiveTheme as _, IndexPath,
    alert::Alert,
    input::{InputEvent, InputState, TextareaState},
    resizable::{h_resizable, resizable_panel},
    select::{SearchableVec, SelectEvent, SelectState},
    status_bar::StatusBar,
};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_config::{Account, Config};
use mailstronaut_core::{
    mime::Projection,
    reply,
    store::drafts::{Draft, DraftSummary},
    store::outbox::Summary,
    worker::Handle,
};
use mailstronaut_mail::compose;
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

use crate::account_actions::Access;
use crate::assistant::Change;
use crate::workspace::Panes;

use draft::save_snapshot;

gpui::actions!(
    mailstronaut,
    [
        #[derive(Eq)]
        /// Show or hide the copy recipient fields.
        ToggleCopies
    ]
);

/// A message is written no wider than it is read.
const SHEET: gpui::Pixels = px(860.);

/// Emitted when the editor closes after an outcome the mailbox should report.
pub enum Event {
    Closed(SharedString),
    /// A message was queued but did not leave. It waits in the outbox.
    NotSent(SharedString),
    Changed,
    /// A reply below a conversation should become a page.
    Expand,
}

#[derive(Clone)]
struct Identity {
    label: SharedString,
    account: String,
    from: String,
    signature: Option<String>,
}

/// At most one store or network operation owns the editor at a time.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Activity {
    Idle,
    Loading,
    Attaching,
    SendingDraft,
    SubmittingQueued,
}

enum Target {
    New(Identity),
    Prepared(Box<Draft>),
    /// A copy of a message with its files, and how many of them are only on the server.
    Forward(Box<Draft>, Arc<Projection>, usize),
    Saved {
        account: String,
        id: String,
    },
    Recover {
        account: String,
        id: String,
    },
}

/// A draft ready for the editor, with anything the user should know about it.
struct Opened {
    draft: Draft,
    warning: Option<String>,
}

impl From<Draft> for Opened {
    fn from(draft: Draft) -> Self {
        Self {
            draft,
            warning: None,
        }
    }
}

pub struct Composer {
    runtime: Arc<Runtime>,
    access: Access,
    lifetime: CancellationToken,
    declaration: CancellationToken,
    config: Option<Arc<Config>>,
    store: Option<Handle>,
    identities: Vec<Identity>,
    identity: Entity<SelectState<SearchableVec<SharedString>>>,
    to: Entity<InputState>,
    cc: Entity<InputState>,
    bcc: Entity<InputState>,
    subject: Entity<InputState>,
    body: Entity<TextareaState>,
    formatting: format::Formatting,
    spelling: spelling::Spelling,
    draft: Option<Draft>,
    /// The draft in the editor, or the one being opened.
    expected: Option<String>,
    /// What an assistant changes in a draft, until that is in the editor.
    changing: Option<(String, Change)>,
    /// Whether this is a reply below the conversation it answers, rather than a page.
    inline: bool,
    focus: FocusHandle,
    /// The last revision in the store: 0 for a new message nothing was typed in yet, which
    /// leaves no draft behind.
    saved_revision: u64,
    generation: u64,
    autosave: CancellationToken,
    send_cancel: CancellationToken,
    activity: Activity,
    copies_open: bool,
    /// People offered under To, Cc and Bcc.
    suggestions: [recipients::List; 3],
    drafts: Vec<DraftSummary>,
    outgoing: Vec<Summary>,
    status: SharedString,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Event> for Composer {}

impl Drop for Composer {
    fn drop(&mut self) {
        self.autosave.cancel();
        // The store owner is a separate thread, so a short wait cannot deadlock.
        // This is what keeps a keystroke typed just before closing the window.
        if let (Some(store), Some(draft)) = (self.store.clone(), self.unsaved()) {
            let (done, wait) = std::sync::mpsc::channel();
            self.runtime.spawn(async move {
                _ = save_snapshot(&store, draft).await;
                _ = done.send(());
            });
            _ = wait.recv_timeout(Duration::from_secs(2));
        }
        self.lifetime.cancel();
    }
}

impl Composer {
    pub fn new(
        runtime: Arc<Runtime>,
        access: Access,
        lifetime: CancellationToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.bind_keys([KeyBinding::new(
            "ctrl-shift-b",
            ToggleCopies,
            Some("Composer"),
        )]);
        recipients::init(cx);
        format::init(cx);
        let line = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let to = line("Name or address", window, cx);
        let cc = line("Copy recipients", window, cx);
        let bcc = line("Blind copy recipients", window, cx);
        let subject = line("", window, cx);
        let suggestions = [&to, &cc, &bcc].map(|field| recipients::list(field, window, cx));
        let body = cx.new(|cx| TextareaState::new(window, cx));
        let identity = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(Vec::<SharedString>::new()),
                None,
                window,
                cx,
            )
        });
        let mut subscriptions = Vec::new();
        for field in [&to, &cc, &bcc, &subject] {
            subscriptions.push(
                cx.subscribe_in(field, window, |this, _, event, window, cx| match event {
                    InputEvent::Change => this.edited(window, cx),
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => this.send(window, cx),
                    _ => {}
                }),
            );
        }
        subscriptions.push(
            cx.subscribe_in(&body, window, |this, _, event, window, cx| {
                match event {
                    InputEvent::Change => this.edited(window, cx),
                    // Ctrl+Enter sends from the body, matching common mail clients.
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => this.send(window, cx),
                    _ => {}
                }
            }),
        );
        // The cursor moved, or the text changed.
        subscriptions.push(cx.observe(&body, |this, _, cx| this.look_again(cx)));
        subscriptions.push(cx.subscribe_in(
            &identity,
            window,
            |this, _, event: &SelectEvent<SearchableVec<SharedString>>, window, cx| {
                let SelectEvent::Confirm(Some(label)) = event else {
                    return;
                };
                if let Some(choice) = this.identities.iter().find(|id| &id.label == label) {
                    let choice = choice.clone();
                    this.choose_identity(choice, window, cx);
                }
            },
        ));
        Self {
            runtime,
            access,
            autosave: lifetime.child_token(),
            send_cancel: lifetime.child_token(),
            declaration: lifetime.child_token(),
            lifetime,
            config: None,
            store: None,
            identities: Vec::new(),
            identity,
            to,
            cc,
            bcc,
            subject,
            body,
            formatting: format::Formatting::default(),
            spelling: spelling::Spelling::default(),
            draft: None,
            expected: None,
            changing: None,
            inline: false,
            focus: cx.focus_handle(),
            saved_revision: 0,
            generation: 0,
            activity: Activity::Idle,
            copies_open: false,
            suggestions,
            drafts: Vec::new(),
            outgoing: Vec::new(),
            status: "".into(),
            error: None,
            _subscriptions: subscriptions,
        }
    }

    /// Apply the last valid configuration. An open draft whose account was disabled
    /// is saved and closed; its stored copy stays available if the account returns.
    pub fn configure(
        &mut self,
        config: &Arc<Config>,
        store: Option<Handle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Accepted operations finish recording their result. Only the
        // current declaration can publish it into this editor or start SMTP.
        self.declaration.cancel();
        self.declaration = self.lifetime.child_token();
        self.generation = self.generation.wrapping_add(1);
        let interrupted_editor =
            matches!(self.activity, Activity::SendingDraft | Activity::Attaching);
        self.activity = Activity::Idle;
        self.drafts.clear();
        self.outgoing.clear();
        self.error = None;
        self.status = "".into();
        self.config = Some(config.clone());
        self.load_spelling(&config.spelling, cx);
        self.store = store;
        self.identities = config
            .accounts
            .iter()
            .flat_map(|account| {
                std::iter::once(&account.address)
                    .chain(&account.aliases)
                    .filter_map(move |address| {
                        let from = compose::sender(address, &account.display_name).ok()?;
                        Some(Identity {
                            label: format!("{from} · {}", account.id).into(),
                            account: account.id.clone(),
                            from,
                            signature: account.signature.clone(),
                        })
                    })
            })
            .collect();
        let labels: Vec<SharedString> = self.identities.iter().map(|id| id.label.clone()).collect();
        self.identity.update(cx, |identity, cx| {
            identity.set_items(SearchableVec::new(labels), window, cx);
        });
        if let Some(draft) = &self.draft {
            if !interrupted_editor && config.account(&draft.account).is_some() {
                self.sync_identity(window, cx);
            } else {
                self.flush(cx);
                self.close_editor(window, cx);
            }
        }
        self.refresh_lists(cx);
    }

    /// Show the editor below a conversation, or as a page with the other drafts.
    pub fn set_inline(&mut self, inline: bool, cx: &mut Context<Self>) {
        if self.inline != inline {
            self.inline = inline;
            cx.notify();
        }
    }

    /// Whether this draft is in the editor, or on its way there.
    pub fn holds(&self, draft: &str) -> bool {
        self.expected.as_deref() == Some(draft)
    }

    /// Whether the user is at a message right now, rather than in another program.
    pub fn is_writing(&self, window: &Window, cx: &App) -> bool {
        self.draft.is_some() && window.is_window_active() && self.is_focused(window, cx)
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    pub const fn has_store(&self) -> bool {
        self.store.is_some()
    }

    /// Drafts and outbox entries that still need a decision from the user.
    pub fn attention(&self) -> usize {
        self.drafts.len()
            + self
                .outgoing
                .iter()
                .filter(|entry| lists::needs_decision(entry))
                .count()
    }

    fn selected_identity(&self, cx: &Context<Self>) -> Option<Identity> {
        let label = self.identity.read(cx).selected_value()?.clone();
        self.identities.iter().find(|id| id.label == label).cloned()
    }

    fn account(&self, id: &str) -> Option<Account> {
        self.config.as_ref()?.account(id).cloned()
    }

    pub const fn busy(&self) -> bool {
        !matches!(self.activity, Activity::Idle)
    }

    /// Read whom to suggest while a message is open, so that new mail counts next time.
    fn refresh_people(&self, cx: &Context<Self>) {
        let (Some(store), Some(config)) = (self.store.clone(), self.config.clone()) else {
            return;
        };
        let accounts = config.account_ids();
        let declaration = self.declaration.clone();
        let job = self.runtime.spawn(async move {
            store
                .people(accounts, chrono::Utc::now().timestamp())
                .await
                .map(Arc::<[_]>::from)
        });
        cx.spawn(async move |this, cx| {
            // Without suggestions every address can still be typed.
            let Ok(Ok(people)) = job.await else { return };
            _ = this.update(cx, |this, cx| {
                if declaration.is_cancelled() {
                    return;
                }
                for list in &this.suggestions {
                    let people = people.clone();
                    list.update(cx, |list, _| list.delegate_mut().set_people(people));
                }
            });
        })
        .detach();
    }

    fn sync_identity(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else {
            return;
        };
        let selected = self
            .identities
            .iter()
            .position(|id| id.account == draft.account && id.from == draft.content.from);
        self.identity.update(cx, |identity, cx| {
            identity.set_selected_index(selected.map(IndexPath::new), window, cx);
        });
    }

    fn choose_identity(&mut self, choice: Identity, window: &Window, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.clone() else {
            return;
        };
        if draft.account == choice.account {
            if let Some(draft) = &mut self.draft
                && draft.content.from != choice.from
            {
                draft.content.from = choice.from;
                draft.revision = draft.revision.saturating_add(1);
                self.schedule_autosave(cx);
            }
            return;
        }
        if self.untouched(&draft) {
            self.switch(Target::New(choice), window, cx);
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        let mut moved = draft.clone();
        moved.content.body = reply::replace_signature(
            &draft.content.body,
            self.account(&draft.account)
                .and_then(|account| account.signature)
                .as_deref(),
            choice.signature.as_deref(),
        );
        // Another account owns different UIDs and credentials: move the content, not
        // the identity. Files are retained and the source draft stops being offered.
        self.autosave.cancel();
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.activity = Activity::Loading;
        let stored = self.saved_revision > 0;
        let job = self.runtime.spawn(async move {
            if !stored {
                save_snapshot(&store, draft.clone()).await?;
            }
            store.ensure_account(choice.account.clone()).await?;
            let copy = store.copy_draft(moved, choice.account, choice.from).await?;
            store.discard_draft(draft.account, draft.id).await?;
            Ok(copy.into())
        });
        Self::watch_load(job, generation, true, window, cx);
        cx.notify();
    }

    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.autosave.cancel();
        self.generation = self.generation.wrapping_add(1);
        self.draft = None;
        self.expected = None;
        self.saved_revision = 0;
        self.copies_open = false;
        for field in [&self.to, &self.cc, &self.bcc, &self.subject] {
            field.update(cx, |field, cx| field.set_value("", window, cx));
        }
        self.body
            .update(cx, |body, cx| body.set_value("", window, cx));
        cx.notify();
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panes = Panes::of(window);
        let narrow = panes.single();
        let beside = panes.about.is_some() && !self.inline;
        // Writing in a short window that is not wide takes the place of the drafts.
        let lists = panes.list > 0 || self.draft.is_none();
        let main = self.draft.as_ref().map_or_else(
            || self.placeholder(cx).into_any_element(),
            |draft| {
                if beside {
                    return self.editor_beside(draft, lists, cx).into_any_element();
                }
                let editor = self.editor(draft, cx);
                if self.inline || narrow {
                    return editor.into_any_element();
                }
                // Like the messages one reads, it lies on a sheet of its own.
                div()
                    .size_full()
                    .p_5()
                    .bg(cx.theme().sidebar)
                    .child(
                        div()
                            .size_full()
                            .max_w(SHEET)
                            .mx_auto()
                            .overflow_hidden()
                            .rounded(cx.theme().radius_lg)
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().background)
                            .child(editor),
                    )
                    .into_any_element()
            },
        );
        div()
            .size_full()
            .key_context("Composer")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ToggleCopies, window, cx| {
                this.toggle_copies(window, cx);
            }))
            .flex()
            .flex_col()
            .text_color(cx.theme().foreground)
            .when_some(self.error.clone(), |view, error| {
                view.child(
                    div()
                        .p_3()
                        .child(Alert::error("composer-error", error).on_close(cx.listener(
                            |this, _, _, cx| {
                                this.error = None;
                                cx.notify();
                            },
                        ))),
                )
            })
            .child(div().flex_1().min_h_0().map(|view| {
                if self.inline {
                    view.child(main)
                } else if narrow && self.draft.is_none() {
                    view.child(self.lists(cx))
                } else if narrow {
                    view.flex()
                        .flex_col()
                        .child(self.lists_button(cx))
                        .child(div().flex_1().min_h_0().child(main))
                } else if beside && !lists {
                    view.child(main)
                } else {
                    view.child(
                        h_resizable("composer-panes")
                            .child(
                                resizable_panel()
                                    .size(px(300.))
                                    .size_range(px(220.)..px(460.))
                                    .fixed()
                                    .child(self.lists(cx)),
                            )
                            .child(resizable_panel().child(main)),
                    )
                }
            }))
            // A message in the editor has this beside its buttons.
            .when(self.draft.is_none() && !self.status.is_empty(), |view| {
                view.child(StatusBar::new().left(self.status.clone()))
            })
    }
}
