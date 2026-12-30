//! Opening, saving and leaving a draft.

use crate::assistant::{Change, Prepared};
use gpui::component::{WindowExt as _, button::ButtonVariant};
use gpui::{Context, SharedString, Window};
use mailstronaut_core::{
    mailto::Mailto,
    mime::Projection,
    reply,
    store::drafts::Draft,
    worker::{self, Handle},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use super::{Activity, Composer, Event, Opened, Target, files::missing_files};

const AUTOSAVE_DELAY: Duration = Duration::from_millis(500);
/// Who types without a pause loses no more than this.
const AUTOSAVE_LATEST: Duration = Duration::from_secs(3);

/// Flatten a spawned store job into one redacted, displayable result.
pub(super) fn joined<T, E: ToString>(
    result: Result<Result<T, E>, tokio::task::JoinError>,
    interrupted: &str,
) -> Result<T, String> {
    result.map_or_else(
        |_| Err(interrupted.to_owned()),
        |outcome| outcome.map_err(|error| error.to_string()),
    )
}

pub(super) async fn save_snapshot(store: &Handle, draft: Draft) -> Result<(), worker::Error> {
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

impl Composer {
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

    pub(super) fn unsaved(&self) -> Option<Draft> {
        self.draft
            .as_ref()
            .filter(|draft| draft.revision > self.saved_revision && !self.untouched(draft))
            .cloned()
    }

    /// Whether there is nothing in it but what every new message has.
    pub(super) fn blank(&self, draft: &Draft) -> bool {
        let content = &draft.content;
        let signature = self.account(&draft.account);
        let signature = signature.and_then(|account| account.signature);
        [
            &content.to,
            &content.cc,
            &content.bcc,
            &content.subject,
            &content.quote,
        ]
        .iter()
        .all(|text| text.is_empty())
            && content.in_reply_to.is_none()
            && content.body == reply::with_signature("", signature.as_deref())
            && self.untouched(draft)
    }

    pub(super) const fn untouched(&self, draft: &Draft) -> bool {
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
                // The editor may hold another draft by now, but a failure is always said.
                let told = match &result {
                    Ok(Ok(())) => generation == this.generation,
                    Ok(Err(error)) => !this.overtaken(*error, generation, revision),
                    Err(_) => true,
                };
                if told {
                    let result = joined(result, "Saving the draft was interrupted.");
                    this.saved(revision, result, cx);
                }
            });
        })
        .detach();
    }

    fn saved(&mut self, revision: u64, result: Result<(), String>, cx: &mut Context<Self>) {
        self.unsaved_since = None;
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

    /// Whether a save failed only because a later one of the same draft overtook it. The
    /// later one says how it went.
    fn overtaken(&self, error: worker::Error, generation: u64, revision: u64) -> bool {
        let later = |draft: &Draft| draft.revision > revision;
        matches!(error, worker::Error::Conflict)
            && generation == self.generation
            && self.draft.as_ref().is_some_and(later)
    }

    pub(super) fn edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.activity == Activity::Leaving {
            return;
        }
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
            let selections = self.body.read(cx).selections();
            let mut cursors: Vec<_> = selections.iter().map(|(range, _)| range.end).collect();
            cursors.sort_unstable();
            content.styles =
                self.formatting
                    .follow(&content.styles, &content.body, &body, &cursors);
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

    pub(super) fn schedule_autosave(&mut self, cx: &Context<Self>) {
        self.autosave.cancel();
        self.autosave = self.lifetime.child_token();
        let (Some(store), Some(draft)) = (self.store.clone(), self.draft.clone()) else {
            return;
        };
        let (cancel, revision, generation) =
            (self.autosave.clone(), draft.revision, self.generation);
        let since = self.unsaved_since.get_or_insert_with(Instant::now);
        let delay = AUTOSAVE_DELAY.min(AUTOSAVE_LATEST.saturating_sub(since.elapsed()));
        if delay.is_zero() {
            // What is typed from here on waits for the next save.
            *since = Instant::now();
        }
        let job = self.runtime.spawn(async move {
            cancel
                .run_until_cancelled(tokio::time::sleep(delay))
                .await?;
            Some(save_snapshot(&store, draft).await)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                match result {
                    Ok(None) => {}
                    Ok(Some(Err(error))) if this.overtaken(error, generation, revision) => {}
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
    pub(super) fn switch(&mut self, target: Target, window: &Window, cx: &mut Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        if self.busy() {
            return;
        }
        if self.activity == Activity::Leaving {
            self.draft = None;
            self.sheet.left = None;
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

    pub(super) fn watch_load(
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
                    Err(error) => {
                        this.error = Some(error.into());
                        // Another sender may have been chosen, and this one stayed.
                        this.sync_identity(window, cx);
                    }
                }
                this.refresh_lists(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn load(
        &mut self,
        draft: Draft,
        stored: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copies_open = !draft.content.cc.is_empty() || !draft.content.bcc.is_empty();
        self.saved_revision = if stored { draft.revision } else { 0 };
        self.unsaved_since = None;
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

    pub(super) fn confirm_discard(&self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub fn refresh_lists(&self, cx: &Context<Self>) {
        let declaration = self.declaration.clone();
        let (Some(store), Some(config)) = (self.store.clone(), self.config.clone()) else {
            return;
        };
        let accounts: Vec<_> = config.account_ids();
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
}
