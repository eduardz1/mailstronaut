//! Taking over a loaded configuration, and the Settings page.

use gpui::base::{ReduceMotionPreference, set_reduce_motion_preference};
use gpui::component::{
    ActiveTheme as _, Disableable as _, Theme, ThemeMode,
    button::Button,
    group_box::GroupBoxVariant,
    setting::{SettingGroup, SettingItem, SettingPage, Settings},
};
use gpui::{
    AppContext as _, Context, IntoElement, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use mailstronaut_config::{
    Animations, Appearance, Config,
    keymap::{self, Keymap},
    source,
};
use mailstronaut_core::{store::browse::Scope, worker::Worker};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

use crate::{
    look,
    preferences::{Preferences, values::Snapshot},
};

use super::{ExportConfiguration, View, Workspace, sync_view};
use crate::keymap::hint;

/// The place of `image_settings` among the groups of the General page.
pub(super) const IMAGES_GROUP: usize = 7;

/// A configuration as it was read, with the store it is for.
struct Loaded {
    /// Absent as long as no configuration could be read.
    owner: Option<Arc<Worker>>,
    config: Result<Option<Config>, source::Error>,
    ownership: source::Ownership,
    /// The colours that the configuration asks for.
    looks: Option<look::Looks>,
    shortcuts: Option<Shortcuts>,
}

/// The keyboard shortcuts as they were read, and from where.
struct Shortcuts {
    path: PathBuf,
    read: Result<Keymap, String>,
    ownership: source::Ownership,
}

impl Shortcuts {
    async fn read(configuration: &Path, executable: &Path, cancel: &CancellationToken) -> Self {
        let path = configuration.with_file_name(keymap::FILE);
        let (read, ownership) = keymap::load(&path, executable, cancel).await;
        Self {
            path,
            read,
            ownership,
        }
    }
}

impl Loaded {
    async fn read(
        path: Option<PathBuf>,
        owner: Option<Arc<Worker>>,
        shared: crate::SharedStore,
        cancel: CancellationToken,
    ) -> Result<Self, String> {
        let path = path.ok_or("Unable to find the folder for the configuration.")?;
        let executable =
            std::env::current_exe().map_err(|_| "Unable to locate configuration helper.")?;
        let config = source::load(path.clone(), &executable, &cancel).await;
        let ownership = tokio::task::spawn_blocking({
            let path = path.clone();
            move || source::ownership(&path)
        });
        let shortcuts = Shortcuts::read(&path, &executable, &cancel).await;
        let looks = match &config {
            Ok(Some(config)) => {
                Some(look::read(&themes(&path), &config.theme, &executable, &cancel).await)
            }
            _ => None,
        };
        let ownership = ownership
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(source::Ownership::Unavailable);
        let owner = if owner.is_some() || config.is_err() {
            owner
        } else {
            // Windows share one store, also one whose opening outlives the window that asked.
            let root = crate::data_folder().ok_or("Unable to locate local mail storage.")?;
            let opened = shared.get_or_try_init(|| crate::open_store(root));
            Some(opened.await?.clone())
        };
        Ok(Self {
            owner,
            config,
            ownership,
            looks,
            shortcuts: Some(shortcuts),
        })
    }
}

/// The folder with theme files.
fn themes(configuration: &Path) -> PathBuf {
    configuration.with_file_name("themes")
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
        self.read_image_sources(window, cx);
        if let Some(looks) = loaded.looks {
            Self::wear(looks, window, cx);
        }
        if let Some(shortcuts) = loaded.shortcuts {
            Self::take_shortcuts(shortcuts, window, cx);
        }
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
            self.view = View::Settings;
            self.read_gate.visibility(false);
        } else if let Some(target) = self.pending_open.take() {
            self.open_pending(target, window, cx);
        }
    }

    /// Go over to a configuration that is in no file.
    #[cfg(test)]
    pub(super) fn adopt_made_up(
        &mut self,
        config: Config,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loaded = Loaded {
            owner: self.owner.clone(),
            config: Ok(Some(config)),
            ownership: source::Ownership::Unavailable,
            looks: None,
            shortcuts: None,
        };
        self.adopt(loaded, window, cx);
    }

    /// Hand a new configuration to everything that depends on it.
    fn apply(&mut self, config: &Arc<Config>, window: &mut Window, cx: &mut Context<Self>) {
        self.accounts = config.account_ids();
        crate::hues::know(&self.accounts, cx);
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
    pub(super) fn configuration_problem(&self) -> Option<String> {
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
        crate::notices::quiet(window, cx);
        self.move_warnings.clear();
        self.account_events.clear();
        let before = std::mem::take(&mut self.account_views);
        let Some(handle) = self.handle() else {
            return;
        };
        let revision = self.declaration.revision();
        for account in &config.accounts {
            let account_id = account.id.clone();
            // Somebody may be typing a password there, or signing in with the browser.
            let same = before.iter().find(|view| view.read(cx).shows(account));
            if let Some(view) = same {
                view.update(cx, |view, cx| {
                    view.configure(config.clone(), account.clone(), cx);
                });
            }
            let view = same.cloned().unwrap_or_else(|| {
                cx.new(|cx| {
                    crate::accounts::AccountPane::new(
                        config.clone(),
                        account.clone(),
                        handle.clone(),
                        self.runtime.clone(),
                        self.account_access.clone(),
                        self.preferences.clone(),
                        self.lifetime.child_token(),
                        window,
                        cx,
                    )
                })
            });
            self.account_events.push(cx.subscribe_in(
                &view,
                window,
                move |this, _, event: &crate::accounts::Event, window, cx| {
                    if revision == this.declaration.revision() {
                        match event {
                            crate::accounts::Event::CheckMail => {
                                this.sync_session.read(cx).retry(&account_id);
                            }
                            crate::accounts::Event::Rules(event) => {
                                this.rules_event(&account_id, *event, window, cx);
                            }
                            crate::accounts::Event::CacheEvicted => {
                                if this
                                    .open
                                    .row
                                    .as_ref()
                                    .is_some_and(|item| item.account == account_id)
                                {
                                    this.retire_open(window, cx);
                                }
                                this.wake_cache_indexes(cx);
                                this.refresh_rows(window, cx);
                            }
                        }
                    }
                },
            ));
            self.account_views.push(view);
        }
    }

    fn apply_appearance(&mut self, config: &Config, window: &mut Window, cx: &mut Context<Self>) {
        set_reduce_motion_preference(
            match config.animations {
                Animations::On => ReduceMotionPreference::Allow,
                Animations::Off => ReduceMotionPreference::Reduce,
                _ => ReduceMotionPreference::System,
            },
            cx,
        );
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

    fn wear(looks: look::Looks, window: &mut Window, cx: &mut Context<Self>) {
        let problem = looks.problem.clone();
        if look::change(looks, window, cx)
            && let Some(problem) = problem
        {
            crate::notices::complain(problem, window, cx);
        }
    }

    fn take_shortcuts(shortcuts: Shortcuts, window: &mut Window, cx: &mut Context<Self>) {
        let Shortcuts {
            path,
            read,
            ownership,
        } = shortcuts;
        if let Some(problem) = crate::keymap::adopt(path, read, ownership, cx) {
            crate::notices::complain(problem, window, cx);
        }
    }

    /// Shortcuts that were changed in an editor are there on coming back to the window.
    pub(super) fn reread_shortcuts(&self, window: &Window, cx: &Context<Self>) {
        let (Some(path), Ok(executable)) = (self.config_path.clone(), std::env::current_exe())
        else {
            return;
        };
        if self.demo {
            return;
        }
        let cancel = self.lifetime.child_token();
        let job = self
            .runtime
            .spawn(async move { Shortcuts::read(&path, &executable, &cancel).await });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(shortcuts) = job.await {
                _ = this.update_in(cx, |_, window, cx| {
                    Self::take_shortcuts(shortcuts, window, cx);
                });
            }
        })
        .detach();
    }

    /// Somebody who writes a theme sees what it looks like on coming back to the window.
    pub(super) fn reread_themes(&self, window: &Window, cx: &Context<Self>) {
        let config = self.declaration.active().map(|config| config.theme.clone());
        let Some((theme, path)) = config.zip(self.config_path.clone()) else {
            return;
        };
        if theme.light.is_none() && theme.dark.is_none() {
            return;
        }
        let Ok(executable) = std::env::current_exe() else {
            return;
        };
        let cancel = self.lifetime.child_token();
        let job = self
            .runtime
            .spawn(async move { look::read(&themes(&path), &theme, &executable, &cancel).await });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(looks) = job.await {
                _ = this.update_in(cx, |_, window, cx| Self::wear(looks, window, cx));
            }
        })
        .detach();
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
        self.judges = config.priority.enabled && self.handle().is_some();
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
        let preferences = self.preferences.read(cx);
        let settings = Settings::new(("mail-settings", preferences.times_shown()))
            .default_selected_index(preferences.first_page())
            .sidebar_width(px(220.))
            .with_group_variant(GroupBoxVariant::Outline)
            .when_some(self.settings_place.as_ref(), Settings::state)
            .page(self.general_settings(cx))
            .pages(
                self.account_views
                    .iter()
                    .map(|view| crate::accounts::AccountPane::page(view, cx)),
            )
            .page(crate::onboarding::Onboarding::page(&self.onboarding))
            .page(crate::keymap::pane::Pane::page(&self.shortcuts, cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.sync_alert(cx))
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
            page.group(Preferences::appearance(preferences, cx))
                .group(Preferences::sync(preferences, cx))
                .group(Preferences::notifications(preferences, cx))
                .group(
                    Preferences::priority(preferences, cx, meaning)
                        .items(self.older_mail_setting(cx)),
                )
                .group(Preferences::spelling(preferences, cx))
                .group(Preferences::translation(preferences, cx))
                .group(Preferences::pictures(preferences, cx))
                .group(self.image_settings(cx))
                .group(Preferences::assistants(preferences, cx))
                .group(Preferences::times(preferences, cx))
        } else {
            page
        };
        // Only a problem is worth a group of its own.
        let problem = self.configuration_problem().or_else(|| {
            self.account_views
                .is_empty()
                .then(|| "There is no account yet. Add one here, or with Home Manager.".into())
        });
        let page = if let Some(problem) = problem {
            page.group(
                crate::preferences::group().title("Account status").item(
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
        crate::preferences::group()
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
                SettingItem::render(move |options, _, cx| {
                    let workspace = export_workspace.clone();
                    Button::new("export-nix")
                        .label("Export to Nix")
                        .tooltip(hint("Export", &ExportConfiguration, cx))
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
                if revision != this.declaration.revision() || this.view != View::Settings {
                    return;
                }
                match result {
                    Ok(Ok(text)) => {
                        crate::config_export::Export::show(text, this.runtime.clone(), window, cx);
                    }
                    _ => {
                        crate::notices::complain(
                            "Unable to export this configuration.",
                            window,
                            cx,
                        );
                    }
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
            shared.get_or_try_init(|| crate::open_store(root.path().to_owned())),
            shared.get_or_try_init(|| crate::open_store(root.path().to_owned())),
        );
        assert!(Arc::ptr_eq(
            first.expect("first owner"),
            second.expect("same owner")
        ));
        assert!(matches!(
            Worker::open(root.path().to_owned()).await,
            Err(mailstronaut_core::worker::Error::ProfileInUse)
        ));
        let cell = Arc::try_unwrap(shared).unwrap_or_else(|_| panic!("unexpected session owner"));
        let owner = cell.into_inner().expect("initialized owner");
        let owner = Arc::try_unwrap(owner).unwrap_or_else(|_| panic!("unexpected worker owner"));
        owner.shutdown().await.expect("shutdown");
    }
}
