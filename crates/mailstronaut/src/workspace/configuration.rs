//! Taking over a loaded configuration, and the Settings page.

use gpui::component::{
    ActiveTheme as _, Disableable as _, Theme, ThemeMode, WindowExt as _,
    button::Button,
    notification::{Notification, NotificationDelivery},
    setting::{SettingGroup, SettingItem, SettingPage, Settings},
};
use gpui::{
    AppContext as _, Context, IntoElement, ParentElement as _, Styled as _, Window, div, px,
};
use mailstronaut_config::{Appearance, Config, source};
use mailstronaut_core::{store::browse::Scope, worker::Worker};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

use crate::preferences::{Preferences, values::Snapshot};

use super::{View, Workspace, saving::AttachmentDownload, sync_view};

/// Concurrent window initialization shares one profile owner, including an
/// initialization that outlives the window which requested it.
pub(super) async fn open_shared_store(
    shared: &crate::SharedStore,
    root: PathBuf,
) -> Result<Arc<Worker>, String> {
    shared
        .get_or_try_init(|| async move {
            let owner = Worker::open(root)
                .await
                .map(Arc::new)
                .map_err(|error| error.to_string())?;
            let store = owner.handle();
            tokio::spawn(async move {
                // A few at a time, so that opening mail never waits for this.
                while matches!(store.look_for_files(10).await, Ok(true)) {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            });
            Ok(owner)
        })
        .await
        .cloned()
}

/// A configuration as it was read, with the store it is for.
struct Loaded {
    /// Absent as long as no configuration could be read.
    owner: Option<Arc<Worker>>,
    config: Result<Option<Config>, source::Error>,
    ownership: source::Ownership,
}

impl Loaded {
    async fn read(
        path: Option<PathBuf>,
        owner: Option<Arc<Worker>>,
        shared: crate::SharedStore,
        cancel: CancellationToken,
    ) -> Result<Self, String> {
        let path = path.ok_or("Unable to locate native Nix configuration.")?;
        let executable =
            std::env::current_exe().map_err(|_| "Unable to locate configuration helper.")?;
        let config = source::load(path.clone(), &executable, &cancel).await;
        let ownership = tokio::task::spawn_blocking(move || source::ownership(&path))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(source::Ownership::Unavailable);
        let owner = if owner.is_some() || config.is_err() {
            owner
        } else {
            let root = directories::BaseDirs::new()
                .ok_or("Unable to locate local mail storage.")?
                .data_local_dir()
                .join("mailstronaut");
            Some(open_shared_store(&shared, root).await?)
        };
        Ok(Self {
            owner,
            config,
            ownership,
        })
    }
}

impl Workspace {
    pub(super) fn load_configuration(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.demo || self.loading_config || self.preferences.read(cx).busy() {
            return;
        }
        self.loading_config = true;
        self.preferences.update(cx, Preferences::loading);
        // An empty mailbox and a mailbox that has yet to be opened must not look alike.
        let opening = self.owner.is_none();
        if opening {
            self.status = "Opening your mail…".into();
        }
        self.list.update(cx, |list, cx| {
            list.delegate_mut().loading |= opening;
            cx.notify();
        });
        let job = self.runtime.spawn(Loaded::read(
            self.config_path.clone(),
            self.owner.clone(),
            self.shared_store.clone(),
            self.lifetime.child_token(),
        ));
        cx.spawn_in(window, async move |this, cx| {
            let loaded = job
                .await
                .unwrap_or_else(|_| Err("Unable to open local mail.".into()));
            _ = this.update_in(cx, |this, window, cx| {
                this.loading_config = false;
                this.list
                    .update(cx, |list, _| list.delegate_mut().loading = false);
                match loaded {
                    Ok(loaded) => this.adopt(loaded, window, cx),
                    Err(error) => {
                        this.status.clone_from(&error);
                        if this.owner.is_none() {
                            this.startup_error = Some(error.clone());
                        }
                        this.preferences
                            .update(cx, |preferences, cx| preferences.failed(error, cx));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Go over to what was read. The last valid configuration stays when this one is not.
    fn adopt(&mut self, loaded: Loaded, window: &mut Window, cx: &mut Context<Self>) {
        self.startup_error = None;
        self.owner = loaded.owner;
        self.start_search(window, cx);
        if self.declaration.apply(loaded.config) {
            self.retire_open(window, cx);
            self.list.update(cx, |list, cx| {
                crate::mailbox::replace(list, Vec::new(), window, cx);
            });
            if let Some(config) = self.declaration.active().cloned() {
                self.apply(&config, window, cx);
            }
        }
        if let Some(problem) = self.configuration_problem() {
            self.status = problem;
        } else {
            self.refresh(window, cx);
        }
        let snapshot = Snapshot {
            path: self.config_path.clone(),
            config: self.declaration.active().cloned(),
            revision: self.declaration.revision(),
            ownership: loaded.ownership,
            error: self.declaration.error().map(|error| error.to_string()),
        };
        self.preferences.update(cx, |preferences, cx| {
            preferences.configure(snapshot, window, cx);
        });
        if self.declaration.active().is_none() {
            self.view = View::Accounts;
            self.read_gate.visibility(false);
        } else if let Some(target) = self.pending_open.take() {
            self.open_notification(target, window, cx);
        }
    }

    /// Hand a new configuration to everything that depends on it.
    fn apply(&mut self, config: &Arc<Config>, window: &mut Window, cx: &mut Context<Self>) {
        self.accounts = config
            .accounts
            .iter()
            .map(|account| account.id.clone())
            .collect();
        if let Scope::Account(account) | Scope::Folder { account, .. } = &self.scope
            && !self.accounts.contains(account)
        {
            self.scope = Scope::Inbox;
        }
        self.browse = crate::mailbox::Browse::default();
        let zone = crate::mailbox::dates::local_zone(config.time_zone.as_deref());
        self.filters.update(cx, |filters, cx| {
            filters.set_zone(zone.clone(), window, cx);
        });
        let handle = self.handle();
        self.reminders.update(cx, |reminders, cx| {
            reminders.configure(config, handle.clone(), zone.clone(), cx);
        });
        self.list
            .update(cx, |list, _| list.delegate_mut().time_zone = zone);
        self.apply_appearance(config, window, cx);
        self.rebuild_accounts(config, window, cx);
        self.composer.update(cx, |composer, cx| {
            composer.configure(config, handle, window, cx);
        });
        self.restart_sync(config, window, cx);
    }

    /// What is wrong with the configuration file, and what that means for the accounts.
    fn configuration_problem(&self) -> Option<String> {
        let error = self.declaration.error()?;
        Some(if self.declaration.active().is_some() {
            format!("{error}. The last valid configuration remains active.")
        } else {
            format!("{error}. No accounts have been started.")
        })
    }

    fn rebuild_accounts(
        &mut self,
        config: &Arc<Config>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.account_lifetime.cancel();
        self.account_lifetime = self.lifetime.child_token();
        self.older_fetch = None;
        self.older_reached.clear();
        window.remove_notification::<AttachmentDownload>(cx);
        self.move_warnings.clear();
        self.account_events.clear();
        self.account_views.clear();
        let Some(handle) = self.handle() else {
            return;
        };
        let revision = self.declaration.revision();
        for account in &config.accounts {
            let account_id = account.id.clone();
            let inbox = account
                .folders
                .inbox
                .clone()
                .unwrap_or_else(|| "INBOX".into());
            let view = cx.new(|cx| {
                crate::accounts::AccountPane::new(
                    config.clone(),
                    account.clone(),
                    handle.clone(),
                    self.runtime.clone(),
                    self.account_access.clone(),
                    self.preferences.clone(),
                    self.account_lifetime.child_token(),
                    window,
                    cx,
                )
            });
            self.account_events.push(cx.subscribe_in(
                &view,
                window,
                move |this, _, event: &crate::accounts::Event, window, cx| {
                    if revision == this.declaration.revision() {
                        match event {
                            crate::accounts::Event::CacheChanged => this.refresh_rows(window, cx),
                            crate::accounts::Event::CacheEvicted => {
                                if this
                                    .selected
                                    .as_ref()
                                    .is_some_and(|item| item.account == account_id)
                                {
                                    this.retire_open(window, cx);
                                }
                                this.wake_cache_indexes();
                                this.refresh_rows(window, cx);
                            }
                            crate::accounts::Event::CredentialsChanged => {
                                this.sync_session
                                    .read(cx)
                                    .include_folder(&account_id, inbox.clone());
                            }
                        }
                    }
                },
            ));
            self.account_views.push(view);
        }
    }

    fn apply_appearance(&mut self, config: &Config, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_override = match config.appearance {
            Appearance::Dark => Some(ThemeMode::Dark),
            Appearance::Light => Some(ThemeMode::Light),
            _ => None,
        };
        if let Some(mode) = self.theme_override {
            Theme::change(mode, Some(window), cx);
        } else {
            Theme::sync_system_appearance(Some(window), cx);
        }
    }

    pub(super) fn toggle_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = if cx.theme().mode.is_dark() {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        self.theme_override = Some(mode);
        Theme::change(mode, Some(window), cx);
        cx.notify();
    }

    /// Restart per-account workers for the active configuration.
    fn restart_sync(&mut self, config: &Arc<Config>, window: &Window, cx: &mut Context<Self>) {
        self.start_meaning(window, cx);
        self.start_priority(config, window, cx);
        self.sync = sync_view::Status::default();
        let handle = self.handle();
        self.desk.configure(config, handle.clone());
        self.faces.configure(config.pictures.enabled);
        self.sync_session.update(cx, |session, cx| {
            session.set_window_active(window.is_window_active());
            session.configure(config, handle, cx);
        });
        self.announcer = self.sync_session.read(cx).announcer();
    }

    pub(super) fn account_settings(&self, cx: &Context<Self>) -> impl IntoElement {
        let settings = Settings::new(("mail-settings", self.declaration.revision()))
            .default_selected_index(self.preferences.read(cx).page_after_reload())
            .sidebar_width(px(220.))
            .page(self.general_settings(cx))
            .pages(
                self.account_views
                    .iter()
                    .map(|view| crate::accounts::AccountPane::page(view, cx)),
            )
            .page(crate::onboarding::Onboarding::page(&self.onboarding));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(settings))
            .child(Preferences::footer(&self.preferences, cx))
    }

    fn general_settings(&self, cx: &Context<Self>) -> SettingPage {
        let preferences = &self.preferences;
        let page = SettingPage::new("General").resettable(false);
        let page = if self.declaration.active().is_some() {
            let meaning = self
                .meaning
                .as_ref()
                .map(crate::mail_semantic::Meaning::state);
            let translation = crate::translation::Translation::installed(self.runtime.handle());
            page.group(Preferences::appearance(preferences, cx))
                .group(Preferences::sync(preferences, cx))
                .group(Preferences::notifications(preferences, cx))
                .group(Preferences::priority(preferences, cx, meaning))
                .group(Preferences::spelling(preferences, cx))
                .group(Preferences::translation(
                    preferences,
                    translation.as_deref(),
                    cx,
                ))
                .group(Preferences::pictures(preferences, cx))
                .group(Preferences::assistants(preferences, cx))
                .group(Preferences::times(preferences, cx))
        } else {
            page.group(Preferences::setup(preferences, cx))
        };
        // Only a problem is worth a group of its own.
        let problem = self.configuration_problem().or_else(|| {
            self.account_views.is_empty().then(|| {
                "No accounts are active. Add an account here or in your Nix declaration.".into()
            })
        });
        let page = if let Some(problem) = problem {
            page.group(
                SettingGroup::new().title("Account status").item(
                    SettingItem::render(move |_, _, _| div().text_sm().child(problem.clone()))
                        .keywords(["accounts", "status", "errors", "reload"]),
                ),
            )
        } else {
            page
        };
        page.group(self.configuration_group(cx))
    }

    /// Where the configuration comes from, and reading or exporting it.
    fn configuration_group(&self, cx: &Context<Self>) -> SettingGroup {
        let loading = self.loading_config;
        let reload_disabled = loading || self.demo || self.preferences.read(cx).busy();
        let export_disabled = self.declaration.active().is_none() || loading;
        let workspace = cx.entity().downgrade();
        let export_workspace = workspace.clone();
        let ownership = self.preferences.read(cx).ownership_label();
        let source_details = self.preferences.clone();
        SettingGroup::new()
            .title("Configuration file")
            .description(ownership)
            .item(
                SettingItem::render(move |_, _, cx| {
                    Preferences::source_details(&source_details, cx)
                })
                .keywords([
                    "source",
                    "path",
                    "Nix",
                    "configuration",
                    "Home Manager",
                ]),
            )
            .item(
                SettingItem::render(move |options, _, _| {
                    let workspace = workspace.clone();
                    Button::new("reload-config")
                        .label(if loading {
                            "Loading…"
                        } else {
                            "Reload configuration"
                        })
                        .disabled(options.is_disabled() || reload_disabled)
                        .on_click(move |_, window, cx| {
                            _ = workspace
                                .update(cx, |this, cx| this.load_configuration(window, cx));
                        })
                })
                .keywords(["reload", "configuration", "Nix", "Home Manager"]),
            )
            .item(
                SettingItem::render(move |options, _, _| {
                    let workspace = export_workspace.clone();
                    Button::new("export-nix")
                        .label("Export to Nix")
                        .tooltip("Ctrl+Shift+E")
                        .disabled(options.is_disabled() || export_disabled)
                        .on_click(move |_, window, cx| {
                            _ = workspace
                                .update(cx, |this, cx| this.export_configuration(window, cx));
                        })
                })
                .keywords(["export", "Nix", "Home Manager", "snapshot"]),
            )
    }

    pub(super) fn export_configuration(&self, window: &Window, cx: &Context<Self>) {
        let Some(config) = self.declaration.active().cloned() else {
            return;
        };
        let revision = self.declaration.revision();
        let job = self
            .runtime
            .spawn_blocking(move || mailstronaut_config::native::export(&config));
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if revision != this.declaration.revision() || this.view != View::Accounts {
                    return;
                }
                match result {
                    Ok(Ok(text)) => {
                        crate::config_export::Export::show(text, this.runtime.clone(), window, cx);
                    }
                    _ => window.push_notification(
                        Notification::error("Unable to export this configuration.")
                            .delivery(NotificationDelivery::InApp),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn concurrent_windows_reuse_the_same_store_owner() {
        let root = tempfile::tempdir().expect("private profile");
        let shared: crate::SharedStore = Arc::new(tokio::sync::OnceCell::new());
        let (first, second) = tokio::join!(
            open_shared_store(&shared, root.path().to_owned()),
            open_shared_store(&shared, root.path().to_owned()),
        );
        let first = first.expect("first owner");
        let second = second.expect("same owner");
        assert!(Arc::ptr_eq(&first, &second));
        drop(first);
        drop(second);
        let reopened = open_shared_store(&shared, root.path().to_owned())
            .await
            .expect("reopened view");
        assert!(matches!(
            Worker::open(root.path().to_owned()).await,
            Err(mailstronaut_core::worker::Error::ProfileInUse)
        ));
        drop(reopened);
        let cell = Arc::try_unwrap(shared).unwrap_or_else(|_| panic!("unexpected session owner"));
        let owner = cell.into_inner().expect("initialized owner");
        let owner = Arc::try_unwrap(owner).unwrap_or_else(|_| panic!("unexpected worker owner"));
        owner.shutdown().await.expect("shutdown");
    }
}
