//! Saving the page to the configuration.

use gpui::{Context, Window};
use mailstronaut_config::{Account, Config, persistence, process::EvaluationError};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};
use tokio_util::sync::CancellationToken;

use super::{Event, Preferences};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    Idle,
    Loading,
    Saving,
    AddingAccount,
    Initializing,
}

pub(super) enum Destination {
    Account(String),
    AddAccount,
}

pub(super) enum WriteRequest {
    Preferences(Value),
    Account(Box<Account>),
    Logins {
        id: String,
        incoming: String,
        outgoing: Option<String>,
    },
    Initialize,
}

impl WriteRequest {
    /// Change the file, unless it no longer says what `expected` does.
    async fn carry_out(
        self,
        executable: PathBuf,
        path: PathBuf,
        expected: Option<Arc<Config>>,
        cancel: CancellationToken,
    ) -> Result<(), persistence::Error> {
        if matches!(self, Self::Initialize) {
            if cancel.is_cancelled() {
                return Err(persistence::Error::Evaluation(EvaluationError::Cancelled));
            }
            return tokio::task::spawn_blocking(move || persistence::initialize(&path))
                .await
                .map_err(|_| persistence::Error::Task)?;
        }
        let expected = expected.as_deref().ok_or(persistence::Error::Task)?;
        match self {
            Self::Initialize => Ok(()),
            Self::Account(account) => {
                persistence::add_account(&executable, &path, expected, *account, &cancel)
                    .await
                    .map(drop)
            }
            Self::Logins {
                id,
                incoming,
                outgoing,
            } => persistence::account_logins(
                &executable,
                &path,
                expected,
                &id,
                incoming,
                outgoing,
                &cancel,
            )
            .await
            .map(drop),
            Self::Preferences(changes) => {
                persistence::preferences(&executable, &path, expected, changes, &cancel)
                    .await
                    .map(drop)
            }
        }
    }
}

impl Preferences {
    pub fn save_logins(
        &mut self,
        id: String,
        incoming: String,
        outgoing: Option<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.dirty() {
            self.error =
                Some("Save or discard pending preferences before changing account logins.".into());
            cx.emit(Event::Changed);
            return;
        }
        self.submit(
            WriteRequest::Logins {
                id,
                incoming,
                outgoing,
            },
            window,
            cx,
        );
    }

    pub(super) fn save(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (Some(draft), Some(initial)) = (&self.draft, &self.initial) else {
            return;
        };
        let changes = match draft.patch(initial) {
            Ok(changes) => changes,
            Err(message) => {
                self.error = Some(message.into());
                cx.emit(Event::Changed);
                return;
            }
        };
        self.submit(WriteRequest::Preferences(changes), window, cx);
    }

    pub(super) fn submit(
        &mut self,
        request: WriteRequest,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let initializing = matches!(request, WriteRequest::Initialize);
        if self.busy()
            || if initializing {
                !self.can_initialize()
            } else {
                !self.editable()
            }
        {
            return;
        }
        let Some(path) = self.snapshot.path.clone() else {
            return;
        };
        let Ok(executable) = std::env::current_exe() else {
            self.error = Some("Unable to locate the configuration helper.".into());
            cx.emit(Event::Changed);
            return;
        };
        let expected = self.snapshot.config.clone();
        let preferred = match &request {
            WriteRequest::Account(account) => Some(Destination::Account(account.id.clone())),
            WriteRequest::Logins { id, .. } => Some(Destination::Account(id.clone())),
            WriteRequest::Initialize => Some(Destination::AddAccount),
            WriteRequest::Preferences(_) => None,
        };
        self.operation = match &request {
            WriteRequest::Initialize => Operation::Initializing,
            WriteRequest::Account(_) => Operation::AddingAccount,
            WriteRequest::Logins { .. } | WriteRequest::Preferences(_) => Operation::Saving,
        };
        let work = self.lifetime.child_token();
        self.work = Some(work.clone());
        self.error = None;
        let (generation, revision) = (self.generation, self.snapshot.revision);
        let job = self
            .runtime
            .spawn(request.carry_out(executable, path, expected, work));
        cx.emit(Event::Changed);
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.operation = Operation::Idle;
                this.work = None;
                match result {
                    Ok(Ok(())) => {
                        this.destination = preferred;
                        cx.emit(Event::Saved(revision));
                    }
                    Ok(Err(error)) => {
                        this.error = Some(error.to_string());
                        cx.emit(Event::Changed);
                    }
                    Err(_) => {
                        this.error = Some("Saving native configuration was interrupted.".into());
                        cx.emit(Event::Changed);
                    }
                }
            });
        })
        .detach();
    }
}
