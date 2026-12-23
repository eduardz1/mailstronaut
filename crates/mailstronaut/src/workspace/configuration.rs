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

impl Workspace {
    #[expect(
        clippy::too_many_lines,
        reason = "One existing atomic configuration adoption path also updates its small preference snapshot"
    )]
    pub(super) fn load_configuration(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.demo || self.loading_config || self.preferences.read(cx).busy() {
            return;
        }
        self.loading_config = true;
        self.preferences
            .update(cx, crate::preferences::Preferences::loading);
        // An empty mailbox and a mailbox that has yet to be opened must not look alike.
        let opening = self.owner.is_none();
        if opening {
            self.status = "Opening your mail…".into();
        }
        self.list.update(cx, |list, cx| {
            list.delegate_mut().loading |= opening;
            cx.notify();
        });
        let path = self.config_path.clone();
        let owner = self.owner.clone();
        let shared_store = self.shared_store.clone();
        let cancel = self.lifetime.child_token();
        let job = self.runtime.spawn(async move {
            let path =
                path.ok_or_else(|| "Unable to locate native Nix configuration.".to_owned())?;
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
                Some(open_shared_store(&shared_store, root).await?)
            };
            Ok::<_, String>((owner, config, ownership))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.loading_config = false;
                this.list
                    .update(cx, |list, _| list.delegate_mut().loading = false);
                let error = match result {
                    Ok(Ok((owner, config, ownership))) => {
                        this.startup_error = None;
                        this.owner = owner;
                        this.start_search(window, cx);
                        if this.declaration.apply(config) {
                            this.retire_open(window, cx);
                            this.list.update(cx, |list, cx| {
                                crate::mailbox::replace(list, Vec::new(), window, cx);
                            });
                            if let Some(config) = this.declaration.active().cloned() {
                                this.accounts = config
                                    .accounts
                                    .iter()
                                    .map(|account| account.id.clone())
                                    .collect();
                                if match &this.scope {
                                    Scope::Inbox | Scope::Kept => false,
                                    Scope::Account(account) | Scope::Folder { account, .. } => {
                                        !this.accounts.contains(account)
                                    }
                                } {
                                    this.scope = Scope::Inbox;
                                }
                                this.browse = crate::mailbox::Browse::default();
                                let zone =
                                    crate::mailbox::dates::local_zone(config.time_zone.as_deref());
                                this.filters.update(cx, |filters, cx| {
                                    filters.set_zone(zone.clone(), window, cx);
                                });
                                let handle = this.handle();
                                this.reminders.update(cx, |reminders, cx| {
                                    reminders.configure(&config, handle, zone.clone(), cx);
                                });
                                this.list.update(cx, |list, _| {
                                    list.delegate_mut().time_zone = zone;
                                });
                                this.apply_appearance(&config, window, cx);
                                this.rebuild_accounts(&config, window, cx);
                                let handle = this.handle();
                                this.composer.update(cx, |composer, cx| {
                                    composer.configure(&config, handle, window, cx);
                                });
                                this.restart_sync(&config, window, cx);
                            }
                        }
                        if let Some(error) = this.declaration.error() {
                            this.status = if this.declaration.active().is_some() {
                                format!("{error}. The last valid configuration remains active.")
                            } else {
                                format!("{error}. No accounts have been started.")
                            };
                        } else {
                            this.refresh(window, cx);
                        }
                        let snapshot = crate::preferences::values::Snapshot {
                            path: this.config_path.clone(),
                            config: this.declaration.active().cloned(),
                            revision: this.declaration.revision(),
                            ownership,
                            error: this.declaration.error().map(|error| error.to_string()),
                        };
                        this.preferences.update(cx, |preferences, cx| {
                            preferences.configure(snapshot, window, cx);
                        });
                        if this.declaration.active().is_none() {
                            this.view = View::Accounts;
                            this.read_gate.visibility(false);
                        } else if let Some(target) = this.pending_open.take() {
                            this.open_notification(target, window, cx);
                        }
                        None
                    }
                    Ok(Err(error)) => Some(error),
                    Err(_) => Some("Unable to open local mail.".into()),
                };
                if let Some(error) = error {
                    this.status.clone_from(&error);
                    if this.owner.is_none() {
                        this.startup_error = Some(error.clone());
                    }
                    this.preferences
                        .update(cx, |preferences, cx| preferences.failed(error, cx));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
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

    #[expect(
        clippy::too_many_lines,
        reason = "Declarative Kit settings composition delegates all field behavior to existing preference components."
    )]
    pub(super) fn account_settings(&self, cx: &Context<Self>) -> impl IntoElement {
        let loading = self.loading_config;
        let reload_disabled = loading || self.demo || self.preferences.read(cx).busy();
        let workspace = cx.entity().downgrade();
        let export_workspace = workspace.clone();
        let export_disabled = self.declaration.active().is_none() || loading;
        let config = self.declaration.active();
        let ownership = self.preferences.read(cx).ownership_label();
        let source_details = self.preferences.clone();
        let configuration = SettingGroup::new()
            .title("Configuration file")
            .description(ownership)
            .item(
                SettingItem::render(move |_, _, cx| {
                    crate::preferences::Preferences::source_details(&source_details, cx)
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
            );
        let general = SettingPage::new("General").resettable(false);
        let general = if config.is_some() {
            general
                .group(crate::preferences::Preferences::appearance(
                    &self.preferences,
                    cx,
                ))
                .group(crate::preferences::Preferences::sync(&self.preferences, cx))
                .group(crate::preferences::Preferences::notifications(
                    &self.preferences,
                    cx,
                ))
                .group(crate::preferences::Preferences::priority(
                    &self.preferences,
                    cx,
                    self.meaning
                        .as_ref()
                        .map(crate::mail_semantic::Meaning::state),
                ))
                .group(crate::preferences::Preferences::spelling(
                    &self.preferences,
                    cx,
                ))
                .group(crate::preferences::Preferences::translation(
                    &self.preferences,
                    crate::translation::Translation::installed(self.runtime.handle()).as_deref(),
                    cx,
                ))
                .group(crate::preferences::Preferences::pictures(
                    &self.preferences,
                    cx,
                ))
                .group(crate::preferences::Preferences::assistants(
                    &self.preferences,
                    cx,
                ))
                .group(crate::preferences::Preferences::times(
                    &self.preferences,
                    cx,
                ))
        } else {
            general.group(crate::preferences::Preferences::setup(
                &self.preferences,
                cx,
            ))
        };
        // Only a problem is worth a group of its own.
        let status = self.declaration.error().map_or_else(
            || {
                self.account_views.is_empty().then(|| {
                    "No accounts are active. Add an account here or in your Nix declaration."
                        .to_owned()
                })
            },
            |error| {
                Some(if config.is_some() {
                    format!("{error}. The last valid configuration remains active.")
                } else {
                    format!("{error}. No accounts have been started.")
                })
            },
        );
        let general = if let Some(status) = status {
            general.group(
                SettingGroup::new().title("Account status").item(
                    SettingItem::render(move |_, _, _| div().text_sm().child(status.clone()))
                        .keywords(["accounts", "status", "errors", "reload"]),
                ),
            )
        } else {
            general
        };
        let general = general.group(configuration);
        let editor = self.preferences.read(cx);
        let settings = Settings::new(("mail-settings", self.declaration.revision()))
            .default_selected_index(editor.page_after_reload())
            .sidebar_width(px(220.))
            .page(general)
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
            .child(crate::preferences::Preferences::footer(
                &self.preferences,
                cx,
            ))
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
