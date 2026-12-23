//! Native composer over the durable draft and outbox store.

mod format;
mod lists;
mod recipients;
mod spelling;
mod translate;

use std::{sync::Arc, time::Duration};

use gpui::assets::IconName;
use gpui::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, WindowExt as _,
    alert::Alert,
    attachment::{
        Attachment, AttachmentContent, AttachmentDescription, AttachmentGroup, AttachmentMedia,
        AttachmentTitle,
    },
    button::{Button, ButtonVariant, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    input::{Input, InputEvent, InputState, TextareaState},
    label::Label,
    resizable::{h_resizable, resizable_panel},
    select::{SearchableVec, Select, SelectEvent, SelectState},
    status_bar::StatusBar,
    toolbar::Toolbar,
};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, PathPromptOptions,
    Render, SharedString, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_config::{Account, Config};
use mailstronaut_core::{
    attachments::read_files,
    mailto::Mailto,
    mime::Projection,
    reply,
    store::outbox::{Draft, DraftSummary, Summary},
    worker::{self, Handle},
};
use mailstronaut_mail::{compose, smtp::Outcome};
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

use crate::account_actions::{Access, Sent};
use crate::assistant::{Change, Prepared};
use crate::workspace::Panes;

const AUTOSAVE_DELAY: Duration = Duration::from_millis(500);

gpui::actions!(
    mailstronaut,
    [
        #[derive(Eq)]
        /// Show or hide the copy recipient fields.
        ToggleCopies
    ]
);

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
        // Accepted operations finish recording their durable result. Only the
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
            if !interrupted_editor
                && config
                    .accounts
                    .iter()
                    .any(|account| account.id == draft.account)
            {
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

    /// A saved answer to a message, unless it is already in the editor.
    pub fn unfinished_reply(&self, account: &str, message_id: &str) -> Option<String> {
        self.drafts
            .iter()
            .find(|draft| {
                draft.account == account && draft.in_reply_to.as_deref() == Some(message_id)
            })
            .map(|draft| draft.id.clone())
    }

    pub fn open_saved(
        &mut self,
        account: String,
        id: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.switch(Target::Saved { account, id }, window, cx);
    }

    /// Open a draft that an assistant left or changed, and make the change here.
    pub fn open_changed(
        &mut self,
        prepared: Prepared,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(change) = prepared.change {
            if !self.busy() && self.holds(&prepared.id) {
                self.change(change, window, cx);
                return;
            }
            self.changing = Some((prepared.id.clone(), change));
        }
        self.open_saved(prepared.account, prepared.id, window, cx);
    }

    fn change(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        for (field, value) in [
            (&self.to, change.to),
            (&self.cc, change.cc),
            (&self.subject, change.subject),
        ] {
            if let Some(value) = value {
                field.update(cx, |field, cx| field.set_value(value, window, cx));
            }
        }
        self.edited(window, cx);
        let Some(draft) = &self.draft else { return };
        self.copies_open |= !draft.content.cc.is_empty();
        let own = reply::own_text(&draft.content.body).len();
        self.change_text(&vec![(0..own, change.text)], window, cx);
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

    pub fn compose_new(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(identity) = self
            .selected_identity(cx)
            .or_else(|| self.identities.first().cloned())
        else {
            self.error = Some("Add an account with a valid address first.".into());
            cx.notify();
            return;
        };
        self.switch(Target::New(identity), window, cx);
    }

    /// Start a message from a `mailto:` link, from the account it was found in or the current one.
    pub fn compose_link(
        &mut self,
        link: Mailto,
        account: Option<&str>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            self.error =
                Some("Another message is still being sent. Open the link again after that.".into());
            cx.notify();
            return;
        }
        let account = account
            .map(str::to_owned)
            .or_else(|| self.selected_identity(cx).map(|identity| identity.account))
            .or_else(|| {
                self.identities
                    .first()
                    .map(|identity| identity.account.clone())
            });
        let draft = account
            .and_then(|id| self.account(&id))
            .and_then(|account| link.draft(&account));
        if let Some(draft) = draft {
            self.open_prepared(draft, window, cx);
        } else {
            self.error = Some("Add an account with a valid address first.".into());
            cx.notify();
        }
    }

    pub fn open_prepared(&mut self, draft: Draft, window: &Window, cx: &mut Context<Self>) {
        self.switch(Target::Prepared(Box::new(draft)), window, cx);
    }

    pub fn open_forward(
        &mut self,
        draft: Draft,
        message: Arc<Projection>,
        on_server: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.switch(
            Target::Forward(Box::new(draft), message, on_server),
            window,
            cx,
        );
    }

    fn selected_identity(&self, cx: &Context<Self>) -> Option<Identity> {
        let label = self.identity.read(cx).selected_value()?.clone();
        self.identities.iter().find(|id| id.label == label).cloned()
    }

    fn account(&self, id: &str) -> Option<Account> {
        self.config
            .as_ref()?
            .accounts
            .iter()
            .find(|account| account.id == id)
            .cloned()
    }

    pub const fn busy(&self) -> bool {
        !matches!(self.activity, Activity::Idle)
    }

    fn unsaved(&self) -> Option<Draft> {
        self.draft
            .as_ref()
            .filter(|draft| draft.revision > self.saved_revision && !self.untouched(draft))
            .cloned()
    }

    const fn untouched(&self, draft: &Draft) -> bool {
        self.saved_revision == 0 && draft.revision == 1
    }

    /// Save pending edits now, without waiting for the autosave delay.
    pub fn flush(&self, cx: &Context<Self>) {
        self.autosave.cancel();
        let (Some(store), Some(draft)) = (self.store.clone(), self.unsaved()) else {
            return;
        };
        let revision = draft.revision;
        let generation = self.generation;
        let job = self
            .runtime
            .spawn(async move { save_snapshot(&store, draft).await });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                this.refresh_lists(cx);
                let result = joined(result, "Saving the draft was interrupted.");
                // The editor may hold another draft by now, but a failure is always said.
                if generation == this.generation || result.is_err() {
                    this.saved(revision, result, cx);
                }
            });
        })
        .detach();
    }

    fn saved(&mut self, revision: u64, result: Result<(), String>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => {
                self.saved_revision = self.saved_revision.max(revision);
                if self
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.revision == revision)
                {
                    self.status = "Saved locally.".into();
                }
            }
            Err(error) => self.error = Some(error.into()),
        }
        cx.notify();
    }

    fn edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (to, cc, bcc, subject, body) = (
            self.to.read(cx).value().to_string(),
            self.cc.read(cx).value().to_string(),
            self.bcc.read(cx).value().to_string(),
            self.subject.read(cx).value().to_string(),
            self.body.read(cx).value().to_string(),
        );
        let Some(draft) = &mut self.draft else {
            return;
        };
        let content = &mut draft.content;
        if content.to == to
            && content.cc == cc
            && content.bcc == bcc
            && content.subject == subject
            && content.body == body
        {
            return;
        }
        content.to = to;
        content.cc = cc;
        content.bcc = bcc;
        content.subject = subject;
        let typed = content.body != body;
        // A single space may have completed the mark of a list.
        let grown = body.len() == content.body.len() + 1;
        if typed {
            let cursor = self.body.read(cx).cursor();
            content.styles = self
                .formatting
                .follow(&content.styles, &content.body, &body, cursor);
            content.body = body;
        }
        draft.revision = draft.revision.saturating_add(1);
        self.status = "Saving…".into();
        if typed {
            self.show_styles(cx);
            if grown {
                self.begin_list(window, cx);
            }
        } else {
            self.know_people(cx);
        }
        self.schedule_autosave(cx);
        cx.notify();
    }

    fn schedule_autosave(&mut self, cx: &Context<Self>) {
        self.autosave.cancel();
        self.autosave = self.lifetime.child_token();
        let (Some(store), Some(draft)) = (self.store.clone(), self.draft.clone()) else {
            return;
        };
        let (cancel, revision, generation) =
            (self.autosave.clone(), draft.revision, self.generation);
        let job = self.runtime.spawn(async move {
            cancel
                .run_until_cancelled(async {
                    tokio::time::sleep(AUTOSAVE_DELAY).await;
                    save_snapshot(&store, draft).await
                })
                .await
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                match result {
                    Ok(None) => {}
                    Ok(Some(saved)) => {
                        this.saved(revision, saved.map_err(|error| error.to_string()), cx);
                        this.refresh_lists(cx);
                    }
                    Err(_) => {
                        this.saved(
                            revision,
                            Err("Saving the draft was interrupted.".into()),
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    /// Finish saving the current edit before replacing the editor's contents.
    fn switch(&mut self, target: Target, window: &Window, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        if self.busy() {
            return;
        }
        self.autosave.cancel();
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.activity = Activity::Loading;
        self.error = None;
        let unsaved = self.unsaved();
        // An answer opened and left as it was is not worth keeping.
        let stored = !matches!(target, Target::New(_) | Target::Prepared(_));
        self.expected = match &target {
            Target::Prepared(draft) | Target::Forward(draft, ..) => Some(draft.id.clone()),
            Target::Saved { id, .. } => Some(id.clone()),
            Target::New(_) | Target::Recover { .. } => None,
        };
        let job = self.runtime.spawn(async move {
            if let Some(draft) = unsaved {
                save_snapshot(&store, draft).await?;
            }
            match target {
                Target::New(identity) => {
                    let mut draft = Draft::new(identity.account, identity.from);
                    draft.content.body = reply::with_signature("", identity.signature.as_deref());
                    Ok(draft.into())
                }
                Target::Prepared(draft) => Ok((*draft).into()),
                Target::Forward(draft, message, on_server) => {
                    forward(&store, *draft, message, on_server).await
                }
                Target::Saved { account, id } => store.draft(account, id).await.map(Opened::from),
                Target::Recover { account, id } => {
                    store.recover_draft(account, id).await.map(Opened::from)
                }
            }
        });
        Self::watch_load(job, generation, stored, window, cx);
        cx.notify();
    }

    fn watch_load(
        job: tokio::task::JoinHandle<Result<Opened, worker::Error>>,
        generation: u64,
        stored: bool,
        window: &Window,
        cx: &Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if generation != this.generation {
                    return;
                }
                this.activity = Activity::Idle;
                match joined(result, "Opening the draft was interrupted.") {
                    Ok(opened) => {
                        this.load(opened.draft, stored, window, cx);
                        this.error = opened.warning.map(SharedString::from);
                    }
                    Err(error) => this.error = Some(error.into()),
                }
                this.refresh_lists(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn load(&mut self, draft: Draft, stored: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.copies_open = !draft.content.cc.is_empty() || !draft.content.bcc.is_empty();
        self.saved_revision = if stored { draft.revision } else { 0 };
        let content = &draft.content;
        for (field, value) in [
            (&self.to, &content.to),
            (&self.cc, &content.cc),
            (&self.bcc, &content.bcc),
            (&self.subject, &content.subject),
        ] {
            field.update(cx, |field, cx| field.set_value(value.clone(), window, cx));
        }
        self.body.update(cx, |body, cx| {
            body.set_value(content.body.clone(), window, cx);
            // Go on where the text ends, above the signature.
            let end = content.body.find("\n\n-- \n").unwrap_or(content.body.len());
            body.set_selected_range(end..end, cx);
        });
        let start_in_body = !content.to.is_empty();
        self.expected = Some(draft.id.clone());
        self.draft = Some(draft);
        self.status = if stored { "Saved locally." } else { "" }.into();
        self.reset_formatting(cx);
        self.sync_identity(window, cx);
        self.refresh_people(cx);
        self.know_people(cx);
        if let Some((id, change)) = self.changing.take()
            && self.holds(&id)
        {
            self.change(change, window, cx);
        }
        if start_in_body {
            self.body.update(cx, |body, cx| body.focus(window, cx));
        } else {
            self.to.update(cx, |to, cx| to.focus(window, cx));
        }
    }

    /// Read whom to suggest while a message is open, so that new mail counts next time.
    fn refresh_people(&self, cx: &Context<Self>) {
        let (Some(store), Some(config)) = (self.store.clone(), self.config.clone()) else {
            return;
        };
        let accounts = config.accounts.iter().map(|item| item.id.clone()).collect();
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

    fn send(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(draft) = self.draft.clone() else {
            return;
        };
        if let Err(error) = draft.content.validate() {
            self.error = Some(format!("Not sent: {error}. Check the recipients.").into());
            cx.notify();
            return;
        }
        let (Some(store), Some(account)) = (self.store.clone(), self.account(&draft.account))
        else {
            self.error = Some("This draft's account is not enabled.".into());
            cx.notify();
            return;
        };
        self.autosave.cancel();
        self.activity = Activity::SendingDraft;
        self.error = None;
        self.status = "Sending…".into();
        self.send_cancel = self.declaration.child_token();
        let declaration = self.declaration.clone();
        let (access, cancel) = (self.access.clone(), self.send_cancel.clone());
        let job = self
            .runtime
            .spawn(async move { access.send_draft(&store, &account, draft, &cancel).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if declaration.is_cancelled() {
                    this.refresh_lists(cx);
                    return;
                }
                this.activity = Activity::Idle;
                match result {
                    Ok(Sent::NotQueued(error)) => {
                        this.status = "Draft kept.".into();
                        this.error = Some(error.into());
                    }
                    Ok(Sent::Queued(outcome)) => {
                        this.saved_revision = this.draft.as_ref().map_or(0, |draft| draft.revision);
                        this.close_editor(window, cx);
                        this.report(&outcome, cx);
                    }
                    Err(_) => {
                        this.error = Some("Sending was interrupted. Check the outbox.".into());
                    }
                }
                this.refresh_lists(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn report(&mut self, outcome: &Result<Outcome, String>, cx: &mut Context<Self>) {
        let text: SharedString = outcome_text(outcome).into();
        self.status = "".into();
        if matches!(outcome, Ok(Outcome::Accepted)) {
            cx.emit(Event::Closed(text));
        } else {
            self.error = Some(text.clone());
            cx.emit(Event::NotSent(text));
        }
    }

    fn submit(&mut self, entry: &Summary, retry: Option<bool>, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let (Some(store), Some(account)) = (self.store.clone(), self.account(&entry.account))
        else {
            self.error = Some("This message's account is not enabled.".into());
            cx.notify();
            return;
        };
        self.activity = Activity::SubmittingQueued;
        self.error = None;
        self.status = "Sending…".into();
        self.send_cancel = self.declaration.child_token();
        let declaration = self.declaration.clone();
        let (access, cancel, id) = (
            self.access.clone(),
            self.send_cancel.clone(),
            entry.id.clone(),
        );
        let job = self.runtime.spawn(async move {
            access
                .submit_queued(&store, &account, id, retry, &cancel)
                .await
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                if declaration.is_cancelled() {
                    this.refresh_lists(cx);
                    return;
                }
                this.activity = Activity::Idle;
                let outcome = result
                    .unwrap_or_else(|_| Err("Sending was interrupted. Check the outbox.".into()));
                this.report(&outcome, cx);
                this.refresh_lists(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn cancel_queued(&self, entry: &Summary, cx: &Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let (account, id) = (entry.account.clone(), entry.id.clone());
        let job = self
            .runtime
            .spawn(async move { store.cancel_submission(account, id).await });
        self.after_store_change(job, "Queued message cancelled. Its draft was restored.", cx);
    }

    fn after_store_change(
        &self,
        job: tokio::task::JoinHandle<Result<(), worker::Error>>,
        success: &'static str,
        cx: &Context<Self>,
    ) {
        let declaration = self.declaration.clone();
        cx.spawn(async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                if declaration.is_cancelled() {
                    return;
                }
                match joined(result, "The change was interrupted.") {
                    Ok(()) => this.status = success.into(),
                    Err(error) => this.error = Some(error.into()),
                }
                this.refresh_lists(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_discard(&self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let generation = self.generation;
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            alert
                .confirm()
                .title("Discard this draft?")
                .description("Its text and attachments will no longer be available.")
                .ok_text("Discard")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    _ = this.update(cx, |this, cx| {
                        if generation == this.generation {
                            this.discard(window, cx);
                        }
                    });
                    true
                })
        });
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(store), Some(draft)) = (self.store.clone(), self.draft.clone()) else {
            return;
        };
        let stored = self.saved_revision > 0;
        self.autosave.cancel();
        let job = self.runtime.spawn(async move {
            store.ensure_account(draft.account.clone()).await?;
            if !stored {
                store.save_draft(draft.clone()).await?;
            }
            store.discard_draft(draft.account, draft.id).await
        });
        self.saved_revision = u64::MAX;
        self.close_editor(window, cx);
        self.after_store_change(job, "Draft discarded.", cx);
    }

    fn attach(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(draft) = self.draft.clone() else {
            return;
        };
        let used: usize = draft.attachments.iter().map(|file| file.bytes).sum();
        let remaining = compose::MAX_ATTACHMENT_BYTES.saturating_sub(used);
        if draft.attachments.len() >= compose::MAX_ATTACHMENTS {
            self.error = Some(
                format!(
                    "A message can have at most {} attachments.",
                    compose::MAX_ATTACHMENTS
                )
                .into(),
            );
            cx.notify();
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        self.autosave.cancel();
        // A portal can stay open indefinitely. Save the pending edit while the
        // chooser is open and order the attachment transaction after that write.
        let unsaved = (draft.revision > self.saved_revision).then(|| draft.clone());
        let pending = unsaved.map(|draft| {
            let store = store.clone();
            self.runtime
                .spawn(async move { save_snapshot(&store, draft).await })
        });
        self.activity = Activity::Attaching;
        self.error = None;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        let runtime = self.runtime.clone();
        let declaration = self.declaration.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Some(selection) = declaration.run_until_cancelled(paths).await else {
                return;
            };
            let active = declaration.clone();
            let job = runtime.spawn(async move {
                if let Some(pending) = pending {
                    pending
                        .await
                        .map_err(|_| "Saving the draft was interrupted.")?
                        .map_err(|error| error.to_string())?;
                }
                let paths = match selection {
                    Ok(Ok(Some(paths))) => paths,
                    Ok(Ok(None)) => return Ok(draft),
                    _ => {
                        return Err("The file chooser is unavailable. Nothing was attached.".into());
                    }
                };
                let files = tokio::task::spawn_blocking(move || read_files(paths, remaining))
                    .await
                    .map_err(|_| "Importing the files was interrupted.".to_owned())??;
                if files.is_empty() {
                    return Ok(draft);
                }
                if active.is_cancelled() {
                    return Err("The draft's account configuration changed.".into());
                }
                store
                    .ensure_account(draft.account.clone())
                    .await
                    .map_err(|e| e.to_string())?;
                store
                    .add_attachments(draft, files)
                    .await
                    .map_err(|e| e.to_string())
            });
            let result = job.await;
            _ = this.update_in(cx, |this, _, cx| {
                if declaration.is_cancelled() {
                    return;
                }
                this.activity = Activity::Idle;
                this.apply_attachments(result, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn remove_attachment(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let (Some(store), Some(draft)) = (self.store.clone(), self.draft.clone()) else {
            return;
        };
        self.autosave.cancel();
        self.activity = Activity::Attaching;
        let declaration = self.declaration.clone();
        let job = self.runtime.spawn(async move {
            store
                .remove_attachment(draft, id)
                .await
                .map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, _, cx| {
                if declaration.is_cancelled() {
                    return;
                }
                this.activity = Activity::Idle;
                this.apply_attachments(result, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_attachments(
        &mut self,
        result: Result<Result<Draft, String>, tokio::task::JoinError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(Ok(draft)) => {
                self.saved_revision = draft.revision;
                self.draft = Some(draft);
                self.status = "Saved locally.".into();
            }
            Ok(Err(error)) => self.error = Some(error.into()),
            Err(_) => self.error = Some("Importing the files was interrupted.".into()),
        }
        cx.notify();
    }

    pub fn refresh_lists(&self, cx: &Context<Self>) {
        let declaration = self.declaration.clone();
        let (Some(store), Some(config)) = (self.store.clone(), self.config.clone()) else {
            return;
        };
        let accounts: Vec<_> = config
            .accounts
            .iter()
            .map(|account| account.id.clone())
            .collect();
        let job = self.runtime.spawn(async move {
            let drafts = store.drafts(accounts.clone()).await?;
            let outgoing = store.outbox(accounts).await?;
            Ok::<_, worker::Error>((drafts, outgoing))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                if declaration.is_cancelled() {
                    return;
                }
                match result {
                    Ok(Ok((drafts, outgoing))) => {
                        this.drafts = drafts;
                        this.outgoing = outgoing;
                    }
                    Ok(Err(error)) => this.error = Some(error.to_string().into()),
                    Err(_) => this.error = Some("Loading drafts was interrupted.".into()),
                }
                cx.emit(Event::Changed);
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_copies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.is_none() || self.busy() {
            return;
        }
        self.copies_open = !self.copies_open;
        if self.copies_open {
            self.cc.update(cx, |cc, cx| cc.focus(window, cx));
        } else if self.cc.focus_handle(cx).is_focused(window)
            || self.bcc.focus_handle(cx).is_focused(window)
        {
            self.to.update(cx, |to, cx| to.focus(window, cx));
        }
        cx.notify();
    }

    /// Send first, then what can be added, then what happens to the draft.
    fn actions(&self, cx: &Context<Self>) -> impl IntoElement {
        let busy = self.busy();
        let sending = matches!(
            self.activity,
            Activity::SendingDraft | Activity::SubmittingQueued
        );
        Toolbar::new("composer-actions")
            // `content` keeps the primary style; a toolbar child is restyled as ghost.
            .content(
                Button::new("send-message")
                    .primary()
                    .icon(IconName::Send)
                    .label("Send")
                    .accessibility_label("Send message")
                    .tooltip("Send message · Ctrl+Enter")
                    .loading(self.activity == Activity::SendingDraft)
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
            )
            .when(sending, |bar| {
                bar.child(
                    Button::new("cancel-send")
                        .ghost()
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.send_cancel.cancel();
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("attach-file")
                    .ghost()
                    .icon(IconName::Paperclip)
                    .accessibility_label("Attach files")
                    .tooltip("Attach files · up to 16 files, 20 MiB in total")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.attach(window, cx))),
            )
            .content(self.format_buttons(cx))
            .content(div().children(self.translate_button(cx)))
            .content(
                div().flex_1().min_w_0().px_2().child(
                    Label::new(self.status.clone())
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .truncate(),
                ),
            )
            .when(self.inline, |bar| {
                bar.child(
                    Button::new("expand-reply")
                        .ghost()
                        .icon(IconName::Maximize)
                        .accessibility_label("Write on a full page")
                        .tooltip("Write on a full page")
                        .disabled(busy)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Expand))),
                )
            })
            .child(
                Button::new("discard-draft")
                    .ghost()
                    .icon(IconName::Trash)
                    .accessibility_label("Discard draft")
                    .tooltip("Discard draft")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_discard(window, cx);
                    })),
            )
    }

    /// One line of the header: a quiet name, and a field without a box of its own.
    fn line(
        name: &'static str,
        field: impl IntoElement,
        end: Option<Button>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .px_6()
            .min_h_10()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Label::new(name)
                    .w(px(56.))
                    .flex_none()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(div().flex_1().min_w_0().child(field))
            .children(end)
    }

    fn fields(&self, cx: &Context<Self>) -> impl IntoElement {
        let busy = self.busy();
        let copies = (!self.copies_open).then(|| {
            Button::new("show-copies")
                .ghost()
                .small()
                .label("Cc Bcc")
                .accessibility_label("Show Cc and Bcc")
                .tooltip("Cc/Bcc · Ctrl+Shift+B")
                // Tab goes from one field to the next; here a space would press the button.
                .tab_stop(false)
                .disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_copies(window, cx)))
        });
        let people = |index: usize, name| {
            recipients::field(
                [&self.to, &self.cc, &self.bcc][index],
                &self.suggestions[index],
                name,
                busy,
            )
        };
        div()
            .flex_none()
            // An answer goes from the account that received the message.
            .when(!self.inline, |view| {
                view.child(Self::line(
                    "From",
                    Select::new(&self.identity)
                        .appearance(false)
                        .accessibility_label("Sending identity")
                        .disabled(busy),
                    None,
                    cx,
                ))
            })
            .child(Self::line("To", people(0, "To recipients"), copies, cx))
            .when(self.copies_open, |view| {
                view.child(Self::line("Cc", people(1, "Cc recipients"), None, cx))
                    .child(Self::line("Bcc", people(2, "Bcc recipients"), None, cx))
            })
            .when(!self.inline, |view| {
                view.child(Self::line(
                    "Subject",
                    Input::new(&self.subject)
                        .appearance(false)
                        .aria_label("Subject")
                        .disabled(busy),
                    None,
                    cx,
                ))
            })
    }

    fn attachments(&self, draft: &Draft, cx: &Context<Self>) -> impl IntoElement {
        let busy = self.busy();
        AttachmentGroup::new("draft-attachments")
            .with_edge_fade(cx.theme().background)
            .children(draft.attachments.iter().map(|file| {
                let id = file.id.clone();
                Attachment::new()
                    .media(AttachmentMedia::new().child(IconName::FileText))
                    .id(SharedString::from(format!("attachment-{}", file.id)))
                    .content(
                        AttachmentContent::new()
                            .title(AttachmentTitle::new(file.name.clone()))
                            .description(AttachmentDescription::new(size_label(file.bytes))),
                    )
                    .when(!busy, |attachment| {
                        attachment.on_remove(cx.listener(move |this, _, window, cx| {
                            this.remove_attachment(id.clone(), window, cx);
                        }))
                    })
            }))
    }

    fn editor(&self, draft: &Draft, cx: &Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.fields(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px_3()
                    .pt_2()
                    .child(self.text_area(cx)),
            )
            .when(!draft.content.quote.is_empty(), |view| {
                view.child(
                    div().flex_none().px_6().py_1().child(
                        Button::new("unfold-quote")
                            .outline()
                            .xsmall()
                            .icon(IconName::Ellipsis)
                            .accessibility_label("Show the quoted message")
                            .tooltip("The earlier message is sent below yours. Show and edit it")
                            .disabled(self.busy())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.unfold_quote(window, cx);
                            })),
                    ),
                )
            })
            .when(!draft.attachments.is_empty(), |view| {
                view.child(
                    div()
                        .flex_none()
                        .px_6()
                        .py_2()
                        .child(self.attachments(draft, cx)),
                )
            })
            .child(
                div()
                    .flex_none()
                    .px_5()
                    .py_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(self.actions(cx)),
            )
    }

    /// Move the earlier message into the text, where it can be read and answered in pieces.
    fn unfold_quote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        let body = &mut draft.content.body;
        let cursor = self.body.read(cx).cursor();
        body.push_str("\n\n");
        body.push_str(&std::mem::take(&mut draft.content.quote));
        let text = body.clone();
        draft.revision = draft.revision.saturating_add(1);
        self.body.update(cx, |body, cx| {
            body.set_value(text, window, cx);
            body.set_selected_range(cursor..cursor, cx);
            body.focus(window, cx);
        });
        self.show_styles(cx);
        self.schedule_autosave(cx);
        cx.notify();
    }

    /// Leaves the editor for the drafts, where both do not fit. The draft is kept.
    fn lists_button(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        div()
            .flex_none()
            .flex()
            .px_4()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("all-drafts")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowLeft)
                    .label("All drafts")
                    .disabled(self.busy())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.flush(cx);
                        this.close_editor(window, cx);
                        this.status = "".into();
                    })),
            )
    }

    fn placeholder(&self, cx: &Context<Self>) -> impl IntoElement {
        let place = div().size_full().flex().items_center().justify_center();
        if self.activity == Activity::Loading {
            // Large files of a forwarded message take a moment to copy.
            return place.child(Empty::new().header(
                EmptyHeader::new().title(EmptyTitle::new().child("Preparing the message…")),
            ));
        }
        place.child(
            Empty::new()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("No draft open"))
                        .description(
                            EmptyDescription::new()
                                .child("Start a new message, or open a saved draft from the list."),
                        ),
                )
                .child(
                    Button::new("new-message-empty")
                        .primary()
                        .label("New message")
                        .disabled(self.store.is_none() || self.identities.is_empty())
                        .on_click(cx.listener(|this, _, window, cx| this.compose_new(window, cx))),
                ),
        )
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = Panes::of(window) == Panes::One;
        let main = self.draft.as_ref().map_or_else(
            || self.placeholder(cx).into_any_element(),
            |draft| self.editor(draft, cx).into_any_element(),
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

/// Flatten a spawned store job into one redacted, displayable result.
fn joined<T, E: ToString>(
    result: Result<Result<T, E>, tokio::task::JoinError>,
    interrupted: &str,
) -> Result<T, String> {
    result.map_or_else(
        |_| Err(interrupted.to_owned()),
        |outcome| outcome.map_err(|error| error.to_string()),
    )
}

async fn save_snapshot(store: &Handle, draft: Draft) -> Result<(), worker::Error> {
    store.ensure_account(draft.account.clone()).await?;
    store.save_draft(draft).await
}

/// Save a forwarded message together with the files that fit in it.
async fn forward(
    store: &Handle,
    draft: Draft,
    message: Arc<Projection>,
    on_server: usize,
) -> Result<Opened, worker::Error> {
    save_snapshot(store, draft.clone()).await?;
    let carried = tokio::task::spawn_blocking(move || reply::forwarded_files(&message))
        .await
        .unwrap_or_default();
    let draft = if carried.files.is_empty() {
        draft
    } else {
        store.add_attachments(draft, carried.files).await?
    };
    Ok(Opened {
        draft,
        warning: missing_files(carried.left_out, on_server),
    })
}

fn missing_files(left_out: usize, on_server: usize) -> Option<String> {
    let files = |count| match count {
        1 => "1 file".to_owned(),
        count => format!("{count} files"),
    };
    match (left_out, on_server) {
        (0, 0) => None,
        (0, count) => Some(format!(
            "{} of the original message stayed on the server because the message is very large. Save what you need from it and attach that here.",
            files(count)
        )),
        (count, _) => Some(format!(
            "{} of the original message could not be attached. A message can hold {} files and {} MiB.",
            files(count),
            compose::MAX_ATTACHMENTS,
            compose::MAX_ATTACHMENT_BYTES / (1024 * 1024)
        )),
    }
}

pub fn size_label(bytes: usize) -> String {
    const KIB: usize = 1024;
    if bytes < KIB {
        format!("{bytes} B")
    } else if bytes < KIB * KIB {
        format!("{} KiB", bytes.div_ceil(KIB))
    } else {
        let tenths = bytes * 10 / (KIB * KIB);
        format!("{}.{} MiB", tenths / 10, tenths % 10)
    }
}

pub fn outcome_text(result: &Result<Outcome, String>) -> String {
    match result {
        Ok(Outcome::Accepted) => "Message accepted by the server.".into(),
        Ok(Outcome::DeliveryUnknown) => {
            "Delivery unknown. Check Sent before deciding whether to send again.".into()
        }
        Ok(Outcome::AuthenticationRequired) => {
            "The server refused the sign-in. Update the account's credentials in Settings, then retry from the outbox.".into()
        }
        Ok(Outcome::TlsFailed) => {
            "The server's certificate could not be verified, so nothing was sent.".into()
        }
        Ok(Outcome::CapabilityUnavailable) => {
            "The server lacks a required security or message capability, so nothing was sent.".into()
        }
        Ok(Outcome::CancelledBeforeSubmission) => {
            "Cancelled before anything was sent. The draft was restored.".into()
        }
        Ok(Outcome::Unreachable) => {
            "Could not reach the mail server, so nothing was sent. Retry it from the outbox.".into()
        }
        Ok(Outcome::Rejected { temporary: true }) => {
            "The server temporarily rejected this message. Retry it from the outbox.".into()
        }
        Ok(Outcome::Rejected { temporary: false }) => {
            "The server rejected this message. Edit it as a new draft from the outbox.".into()
        }
        Err(error) => error.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Outcome, outcome_text, size_label};

    #[test]
    fn a_forward_says_which_files_it_could_not_bring() {
        assert_eq!(super::missing_files(0, 0), None);
        let too_many = super::missing_files(2, 0).expect("left out");
        assert!(too_many.starts_with("2 files of the original") && too_many.contains("20 MiB"));
        let remote = super::missing_files(0, 1).expect("on the server");
        assert!(remote.starts_with("1 file of the original message stayed on the server"));
    }

    #[test]
    fn attachment_sizes_read_naturally_at_each_unit_boundary() {
        assert_eq!(size_label(0), "0 B");
        assert_eq!(size_label(1023), "1023 B");
        assert_eq!(size_label(1024), "1 KiB");
        assert_eq!(size_label(1025), "2 KiB");
        assert_eq!(size_label(5 * 1024 * 1024), "5.0 MiB");
    }

    #[test]
    fn only_acceptance_claims_delivery_and_unknown_never_suggests_a_blind_retry() {
        assert!(outcome_text(&Ok(Outcome::Accepted)).contains("accepted"));
        let unknown = outcome_text(&Ok(Outcome::DeliveryUnknown));
        assert!(unknown.contains("Check Sent"));
        assert!(!unknown.to_lowercase().contains("retry"));
        for refused in [
            Outcome::TlsFailed,
            Outcome::CapabilityUnavailable,
            Outcome::CancelledBeforeSubmission,
            Outcome::Unreachable,
        ] {
            assert!(!outcome_text(&Ok(refused)).contains("accepted"));
        }
        assert_eq!(outcome_text(&Err("static".into())), "static");
    }
}
