//! One sync loop per account. Automatic sync also maintains an IDLE
//! connection that wakes it as soon as the inbox changes.
//!
//! IDLE only says "look now": every change still goes through the ordinary cycle, and
//! polling still covers the other folders and any server that does not offer IDLE.
//!
//! Failures stay per account and cached mail stays readable. Refused credentials stop
//! that account's retries, so a wrong password cannot lock it at the server. A locked keyring
//! is waited for, and anything that may pass by itself is tried again.

mod engine;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use gpui::{Context, EventEmitter};
use mailstronaut_config::Config;
use mailstronaut_core::worker::Handle;
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

use crate::{
    account_actions::{Access, Cycle},
    local_model::LocalModel,
    mail_priority::PriorityEngine,
};
use engine::Engine;

const NEW_MAIL_WITHIN_SECONDS: i64 = 3 * 24 * 3600;

/// Progress of one folder's history pass: `completed` of `total` messages reviewed.
/// `total` is None until the server reports how many messages the folder holds.
#[derive(Clone)]
pub struct Fetch {
    pub folder: String,
    pub completed: u32,
    pub total: Option<u32>,
    /// Cancels this exact cycle. Exposed only after queued server actions settle.
    pub cancel: CancellationToken,
}

#[derive(Clone)]
pub struct Failure {
    pub message: String,
    pub retry_after: Option<Duration>,
    pub help: Help,
}

/// What the user can do about a failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Help {
    Retry,
    Unlock,
    SignIn,
}

#[derive(Clone)]
pub enum Update {
    Started(String),
    Finished(String, Result<Cycle, Failure>),
    Cancelled(String),
    /// New mail was saved while the cycle continues.
    Arrived,
    /// Fetch progress for one folder of an account, while its cycle runs.
    Progress(String, Fetch),
}

/// Application-owned polling lifetime. Window views subscribe to updates, but
/// their destruction does not by itself stop the account loops.
pub struct Session {
    runtime: Arc<Runtime>,
    access: Access,
    lifetime: CancellationToken,
    engine: Option<Engine>,
    /// Finds what needs attention, also while there is no window.
    priority: Option<PriorityEngine>,
    generation: u64,
    announcer: Option<Arc<crate::mail_notify::Announcer>>,
    announced_through: HashMap<String, i64>,
    announced_count: HashMap<String, u32>,
    /// What was announced because it needs attention. It can be found again.
    announced: HashSet<i64>,
    /// Older mail is no news, in UTC seconds.
    started: i64,
    config: Option<Arc<Config>>,
    store: Option<Handle>,
    window_active: bool,
    /// Account and name of the folder that is on the screen, if it is not a common one.
    open: Option<(String, String)>,
    #[cfg(test)]
    observed_failure: bool,
}

/// A sync update delivered to a currently attached window.
pub enum Event {
    /// A change in sync progress or outcome.
    Sync(Update),
    /// Something was found to need attention.
    Attention,
    /// The user explicitly activated a new-mail notification.
    Open(crate::mail_notify::Opened),
}
impl EventEmitter<Event> for Session {}

impl Session {
    /// Construct a retained sync owner without starting network activity.
    pub fn new(runtime: Arc<Runtime>) -> Self {
        Self {
            runtime,
            access: Access::default(),
            lifetime: CancellationToken::new(),
            engine: None,
            priority: None,
            generation: 0,
            announcer: None,
            announced_through: HashMap::new(),
            announced_count: HashMap::new(),
            announced: HashSet::new(),
            started: chrono::Utc::now().timestamp(),
            config: None,
            store: None,
            window_active: false,
            open: None,
            #[cfg(test)]
            observed_failure: false,
        }
    }

    /// Share the same credential access state with foreground account actions.
    pub fn access(&self) -> Access {
        self.access.clone()
    }

    /// Whether the active declaration asks the app to continue after close.
    pub fn background_enabled(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|config| config.background.enabled)
    }

    /// Replace the active account loops when the declaration changes.
    pub fn configure(&mut self, config: &Arc<Config>, store: Option<Handle>, cx: &Context<Self>) {
        self.engine = None;
        self.priority = None;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.config = Some(config.clone());
        self.store.clone_from(&store);
        if self.announcer.is_none() {
            let announcer = Arc::new(crate::mail_notify::Announcer::start(&self.runtime));
            announcer.set_window_active(self.window_active);
            let opened = announcer.opened.clone();
            self.announcer = Some(announcer);
            cx.spawn(async move |this, cx| {
                while let Ok(click) = opened.recv().await {
                    if this
                        .update(cx, |_, cx| cx.emit(Event::Open(click)))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        let Some(store) = store else {
            return;
        };
        self.start_priority(config, &store, cx);
        let (engine, mut updates) = Engine::start(
            &self.runtime,
            &self.access,
            &store,
            config,
            self.lifetime.child_token(),
        );
        engine.open_folder(self.open.as_ref(), false);
        self.engine = Some(engine);
        cx.spawn(async move |this, cx| {
            while let Some(update) = updates.recv().await {
                if this
                    .update(cx, |this, cx| {
                        if generation == this.generation {
                            #[cfg(test)]
                            {
                                this.observed_failure |=
                                    matches!(&update, Update::Finished(_, Err(_)));
                            }
                            if let Update::Finished(account, Ok(_)) = &update {
                                this.look_for_new_mail(account.clone(), cx);
                            }
                            if matches!(&update, Update::Finished(..) | Update::Arrived) {
                                this.judge();
                            }
                            cx.emit(Event::Sync(update));
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn automatic(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|config| config.sync.automatic)
    }

    /// Wake automatic workers for application events.
    pub fn wake_all(&self) {
        if self.automatic() {
            self.sync_all();
        }
    }

    /// Explicitly request a pass even if automatic synchronization is off.
    pub fn sync_all(&self) {
        if let Some(engine) = &self.engine {
            engine.wake_all();
        }
    }

    /// Retry one account on explicit request without waking its siblings.
    pub fn retry(&self, id: &str) {
        if let Some(account) = self
            .engine
            .as_ref()
            .and_then(|engine| engine.accounts.get(id))
        {
            account.wake.notify_one();
        }
    }

    /// Keep the folder that is on the screen up to date, and look at it now.
    pub fn open_folder(&mut self, folder: Option<(String, String)>) {
        self.open = folder;
        if let Some(engine) = &self.engine {
            engine.open_folder(self.open.as_ref(), self.automatic());
        }
    }

    /// Keep desktop notification visibility in sync with the active window.
    pub fn set_window_active(&mut self, active: bool) {
        self.window_active = active;
        if let Some(announcer) = &self.announcer {
            announcer.set_window_active(active);
        }
        if active && let Some(announcer) = &self.announcer {
            for (account, _) in self.announced_count.drain() {
                announcer.withdraw(&account);
            }
        }
    }

    /// The view can mark itself inactive when it is destroyed.
    pub fn announcer(&self) -> Option<Arc<crate::mail_notify::Announcer>> {
        self.announcer.clone()
    }

    /// Look for what needs attention in mail that came.
    pub fn judge(&self) {
        if let Some(priority) = &self.priority {
            priority.wake();
        }
    }

    fn start_priority(&mut self, config: &Config, store: &Handle, cx: &Context<Self>) {
        if !config.priority.enabled {
            return;
        }
        let (engine, mut found) = PriorityEngine::start(
            &self.runtime,
            store.clone(),
            config,
            LocalModel::installed(self.runtime.handle()),
            self.lifetime.child_token(),
        );
        self.priority = Some(engine);
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            while let Some(messages) = found.recv().await {
                let applied = this.update(cx, |this, cx| {
                    if generation == this.generation {
                        cx.emit(Event::Attention);
                        this.announce_found(messages, cx);
                    }
                });
                if applied.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Announce what needs attention in the reader's own folders. The rest of the mail there is
    /// for when they look, unlike that of the inbox.
    fn announce_found(&self, messages: Vec<i64>, cx: &Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let (generation, since) = (self.generation, self.started);
        let now = chrono::Utc::now().timestamp();
        let job = self
            .runtime
            .spawn(async move { store.worth_announcing(messages, since, now).await });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(found)) = job.await else {
                return;
            };
            _ = this.update(cx, |this, _| {
                if generation != this.generation {
                    return;
                }
                let hidden = (this.announcer.as_ref()).is_some_and(|item| !item.window_active());
                let mut news: HashMap<String, Vec<_>> = HashMap::new();
                for (account, mail) in found {
                    if this.announced.insert(mail.id) && hidden {
                        news.entry(account).or_default().push(mail);
                    }
                }
                for (account, mail) in news {
                    this.announce(&account, &mail);
                }
            });
        })
        .detach();
    }

    fn look_for_new_mail(&self, account: String, cx: &Context<Self>) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let after = self.announced_through.get(&account).copied();
        let since = chrono::Utc::now().timestamp() - NEW_MAIL_WITHIN_SECONDS;
        let asked = account.clone();
        let generation = self.generation;
        let job = self
            .runtime
            .spawn(async move { store.new_mail(asked, after, since, 100).await });
        cx.spawn(async move |this, cx| {
            let Ok(Ok((newest, mail))) = job.await else {
                return;
            };
            _ = this.update(cx, |this, _| {
                if generation != this.generation {
                    return;
                }
                this.announced_through.insert(account.clone(), newest);
                if this
                    .announcer
                    .as_ref()
                    .is_some_and(|item| !item.window_active())
                {
                    this.announce(&account, &mail);
                }
            });
        })
        .detach();
    }

    fn announce(&mut self, account: &str, mail: &[mailstronaut_core::store::analysis::NewMail]) {
        let (Some(config), Some(announcer)) = (&self.config, &self.announcer) else {
            return;
        };
        let Some(item) = config.account(account) else {
            return;
        };
        if mail.is_empty() || !config.notifications.enabled {
            return;
        }
        let count = self.announced_count.entry(account.to_owned()).or_default();
        *count = count.saturating_add(u32::try_from(mail.len()).unwrap_or(u32::MAX));
        let latest = config
            .notifications
            .show_preview
            .then(|| mail.first())
            .flatten();
        announcer.show(account, &item.display_name, *count, latest, mail.first());
    }

    #[cfg(test)]
    pub(crate) const fn observed_failure(&self) -> bool {
        self.observed_failure
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}
