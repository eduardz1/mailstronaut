//! The page of an account in Settings.

use std::sync::Arc;

use gpui::component::{
    Disableable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    form::{Field, Form},
    input::{Input, InputState},
    setting::{SettingItem, SettingPage},
};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _,
};
use mailstronaut_config::{Account, Auth, Config};
use mailstronaut_core::{
    store::{flags, retention::Evicted},
    worker::Handle,
};
use tokio::{runtime::Runtime, task::JoinHandle};
use tokio_util::sync::CancellationToken;

use crate::{
    account_actions::{self, Access},
    rules::list,
};

pub enum Event {
    CheckMail,
    CacheEvicted,
    Rules(list::Event),
}

enum Outcome {
    Saved,
    SignedIn,
    Unlocked,
    Evicted(Evicted),
}

pub struct AccountPane {
    config: Arc<Config>,
    account: Account,
    store: Handle,
    runtime: Arc<Runtime>,
    access: Access,
    lifetime: CancellationToken,
    password: Entity<InputState>,
    smtp_password: Entity<InputState>,
    login: Entity<InputState>,
    smtp_login: Entity<InputState>,
    preferences: Entity<crate::preferences::Preferences>,
    pub rules: Entity<list::List>,
    _rules: Subscription,
    cancel: CancellationToken,
    busy: bool,
    status: String,
}

impl EventEmitter<Event> for AccountPane {}

impl Drop for AccountPane {
    fn drop(&mut self) {
        self.lifetime.cancel();
        self.cancel.cancel();
    }
}

impl AccountPane {
    #[expect(
        clippy::too_many_arguments,
        reason = "The account view receives shared mail services and a configuration cancellation token alongside GPUI's window/context pair."
    )]
    pub fn new(
        config: Arc<Config>,
        account: Account,
        store: Handle,
        runtime: Arc<Runtime>,
        access: Access,
        preferences: Entity<crate::preferences::Preferences>,
        lifetime: CancellationToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Password or app password")
        });
        let smtp_password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Outgoing password or app password")
        });
        let login =
            cx.new(|cx| InputState::new(window, cx).default_value(account.user_name.clone()));
        let smtp_login = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(account.smtp_user_name.clone().unwrap_or_default())
                .placeholder(account.outgoing_user_name().to_owned())
        });
        let status = if config.sync.automatic {
            "Mail is checked automatically."
        } else {
            "Mail is checked only when you ask."
        }
        .into();
        for input in [&password, &smtp_password] {
            cx.observe(input, |_, _, cx| cx.notify()).detach();
        }
        let zone = crate::mailbox::dates::local_zone(config.time_zone.as_deref());
        let rules = cx.new(|cx| {
            list::List::new(
                account.clone(),
                zone,
                store.clone(),
                runtime.clone(),
                preferences.clone(),
                cx,
            )
        });
        let events = cx.subscribe(&rules, |_, _, event: &list::Event, cx| {
            cx.emit(Event::Rules(*event));
        });
        Self {
            rules,
            _rules: events,
            config,
            account,
            store,
            runtime,
            access,
            cancel: lifetime.child_token(),
            lifetime,
            password,
            smtp_password,
            login,
            smtp_login,
            preferences,
            busy: false,
            status,
        }
    }

    /// Whether this is the page of the account, with every detail as it is but its rules.
    pub fn shows(&self, account: &Account) -> bool {
        let mut same = self.account.clone();
        same.rules.clone_from(&account.rules);
        same == *account
    }

    pub fn configure(&mut self, config: Arc<Config>, account: Account, cx: &mut Context<Self>) {
        let zone = crate::mailbox::dates::local_zone(config.time_zone.as_deref());
        self.rules.update(cx, |rules, cx| {
            rules.configure(account.clone(), zone, cx);
        });
        self.account = account;
        self.config = config;
        cx.notify();
    }

    fn begin(&mut self, status: &str, cx: &mut Context<Self>) -> Option<CancellationToken> {
        if self.busy {
            return None;
        }
        self.cancel = self.lifetime.child_token();
        self.busy = true;
        self.status = status.into();
        cx.notify();
        Some(self.cancel.clone())
    }

    fn save(&mut self, outgoing: bool, window: &mut Window, cx: &mut Context<Self>) {
        let input = if outgoing {
            self.smtp_password.clone()
        } else {
            self.password.clone()
        };
        let value = input.read(cx).value().to_string();
        if value.is_empty() || value.len() > mailstronaut_mail::credentials::MAX_SECRET_BYTES {
            self.status = "Enter a password first.".into();
            cx.notify();
            return;
        }
        let Some(cancel) = self.begin("Saving in encrypted keyring…", cx) else {
            return;
        };
        input.update(cx, |input, cx| input.set_value("", window, cx));
        let account = self.account.clone();
        let access = self.access.clone();
        let job = self.runtime.spawn(async move {
            access
                .save_password(&account, outgoing, value, &cancel)
                .await
                .map(|()| Outcome::Saved)
        });
        Self::watch(job, cx);
    }

    fn sign_in(&mut self, outgoing: bool, cx: &mut Context<Self>) {
        let Some(cancel) = self.begin("Waiting for browser sign-in…", cx) else {
            return;
        };
        let account = self.account.clone();
        let access = self.access.clone();
        let job = self.runtime.spawn(async move {
            access
                .sign_in(&account, outgoing, &cancel)
                .await
                .map(|()| Outcome::SignedIn)
        });
        Self::watch(job, cx);
    }

    /// Checking by itself never asks to unlock the keyring. Somebody who presses the button is
    /// there to answer.
    fn check_mail(&mut self, cx: &mut Context<Self>) {
        let Some(cancel) = self.begin("Opening the encrypted keyring…", cx) else {
            return;
        };
        let access = self.access.clone();
        let job = self
            .runtime
            .spawn(async move { access.unlock(&cancel).await.map(|()| Outcome::Unlocked) });
        Self::watch(job, cx);
    }

    fn confirm_eviction(&self, days: u32, window: &mut Window, cx: &mut Context<Self>) {
        let pane = cx.entity().downgrade();
        let account = self.account.display_name.clone();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let pane = pane.clone();
            dialog
                .confirm()
                .title("Remove old cached mail?")
                .description(format!(
                    "Remove downloaded mail older than {days} days for {account}. Server copies stay in place. The app keeps drafts, starred mail, reminders and pending changes."
                ))
                .ok_text("Remove local copies")
                .on_ok(move |_, _, cx| {
                    _ = pane.update(cx, Self::evict);
                    true
                })
        });
    }

    fn evict(&mut self, cx: &mut Context<Self>) {
        if self.config.sync.initial_days.is_none() || self.lifetime.is_cancelled() {
            return;
        }
        let Some(cancel) = self.begin("Removing old cached mail…", cx) else {
            return;
        };
        let cutoff = account_actions::history_floor(&self.config, chrono::Utc::now().timestamp());
        let account = self.account.clone();
        let store = self.store.clone();
        let job = self.runtime.spawn(async move {
            let context = flags::context(&account).map_err(|error| error.to_string())?;
            store
                .evict_cached_before(account.id, context, cutoff, cancel)
                .await
                .map(Outcome::Evicted)
                .map_err(|error| error.to_string())
        });
        Self::watch(job, cx);
    }

    fn watch(job: JoinHandle<Result<Outcome, String>>, cx: &Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = job
                .await
                .unwrap_or_else(|_| Err("Account operation did not finish.".into()));
            _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.status = match result {
                    Ok(Outcome::Saved) => {
                        cx.emit(Event::CheckMail);
                        "Password saved. Looking for mail…".into()
                    }
                    Ok(Outcome::SignedIn) => {
                        cx.emit(Event::CheckMail);
                        "Signed in. Looking for mail…".into()
                    }
                    Ok(Outcome::Unlocked) => {
                        cx.emit(Event::CheckMail);
                        "Checking for mail.".into()
                    }
                    Ok(Outcome::Evicted(evicted)) => {
                        if evicted.messages > 0 {
                            cx.emit(Event::CacheEvicted);
                        }
                        let messages = evicted.messages;
                        if evicted.cleanup_pending {
                            format!("Removed {messages} cached messages. Run cleanup again to retry file removal.")
                        } else {
                            format!("Removed {messages} cached messages.")
                        }
                    }
                    Err(error) => error,
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn authentication(&self, outgoing: bool, cx: &Context<Self>) -> impl IntoElement {
        let password = matches!(self.account.auth_for(outgoing), Auth::Password { .. });
        let input = if outgoing {
            &self.smtp_password
        } else {
            &self.password
        };
        let typed = !input.read(cx).value().is_empty();
        div()
            .flex()
            .items_center()
            .gap_3()
            .when(password, |view| {
                view.child(
                    div().flex_1().child(
                        Input::new(input)
                            .aria_label(if outgoing {
                                "Outgoing password"
                            } else {
                                "Incoming password"
                            })
                            .mask_toggle()
                            .disabled(self.busy),
                    ),
                )
                .child(
                    Button::new(if outgoing { "save-smtp" } else { "save-imap" })
                        .label("Save password")
                        .when(typed, gpui::component::button::ButtonVariants::primary)
                        .disabled(self.busy)
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.save(outgoing, window, cx)),
                        ),
                )
            })
            .when(!password, |view| {
                view.child(
                    Button::new(if outgoing { "oauth-smtp" } else { "oauth-imap" })
                        .label("Sign in with browser")
                        .disabled(self.busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.sign_in(outgoing, cx))),
                )
            })
    }

    pub fn page(view: &Entity<Self>, cx: &App) -> SettingPage {
        let account = &view.read(cx).account;
        let title = account.id.clone();
        let description = account.incoming_endpoint().map_or_else(
            || account.address.clone(),
            |endpoint| format!("{} at {}:{}", account.address, endpoint.host, endpoint.port),
        );
        let controls = view.clone();
        SettingPage::new(title)
            .description(description)
            .resettable(false)
            .group(
                crate::preferences::group()
                    .title("Signing in")
                    .description("Passwords are kept in the encrypted keyring of your desktop.")
                    .item(
                        SettingItem::render(move |_, _, _| controls.clone()).keywords([
                            "password",
                            "sign in",
                            "OAuth",
                            "sync",
                            "cancel",
                            "cache",
                            "retention",
                            &account.address,
                        ]),
                    ),
            )
            .group(list::List::group(&view.read(cx).rules, cx))
    }
}

impl AccountPane {
    fn save_logins(&self, window: &Window, cx: &mut Context<Self>) {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let outgoing = Some(text(&self.smtp_login)).filter(|login| !login.is_empty());
        let mut changes = serde_json::Map::new();
        changes.insert("userName".into(), text(&self.login).into());
        changes.insert("smtpUserName".into(), outgoing.into());
        let id = self.account.id.clone();
        self.preferences.update(cx, |preferences, cx| {
            preferences.change_account(id, changes, window, cx);
        });
    }
}

impl Render for AccountPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fixed = !self.preferences.read(cx).editable() || self.preferences.read(cx).busy();
        let separate = self.account.smtp_auth.is_some();
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_4()
            .child(
                Form::vertical()
                    .columns(2)
                    .child(
                        Field::new()
                            .col_span(2)
                            .label(if separate {
                                "Incoming mail"
                            } else {
                                "Password"
                            })
                            .child(self.authentication(false, cx)),
                    )
                    .when(separate, |form| {
                        form.child(
                            Field::new()
                                .col_span(2)
                                .label("Outgoing mail")
                                .child(self.authentication(true, cx)),
                        )
                    })
                    .child(
                        Field::new().label("Incoming login").child(
                            Input::new(&self.login)
                                .aria_label("Incoming login")
                                .disabled(fixed),
                        ),
                    )
                    .child(
                        Field::new().label("Outgoing login").child(
                            Input::new(&self.smtp_login)
                                .aria_label("Outgoing login")
                                .disabled(fixed),
                        ),
                    ),
            )
            .child(
                Button::new("save-logins")
                    .label("Save login names")
                    .disabled(fixed)
                    .on_click(cx.listener(|this, _, window, cx| this.save_logins(window, cx))),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        Button::new("sync")
                            .outline()
                            .label("Check for mail")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.check_mail(cx))),
                    )
                    .when(self.busy, |view| {
                        view.child(Button::new("cancel").ghost().label("Cancel").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.cancel.cancel();
                                cx.notify();
                            }),
                        ))
                    }),
            )
            .when_some(self.config.sync.initial_days, |view, days| {
                view.child(
                    Button::new("evict-older-cache")
                        .label(format!("Remove cached mail older than {days} days"))
                        .disabled(self.busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.confirm_eviction(days, window, cx);
                        })),
                )
            })
            .when(!self.status.is_empty(), |view| {
                view.child(
                    div()
                        .id("account-status")
                        .role(Role::Status)
                        .aria_label(self.status.clone())
                        .text_sm()
                        .child(self.status.clone()),
                )
            })
    }
}
