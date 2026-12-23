//! Problems with an account that need the reader.

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    ActiveTheme as _, Disableable as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
};
use gpui::{
    Context, IntoElement, ParentElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
};
use std::fmt::Write as _;

use super::Workspace;

/// An error as a person would write it: these come from several libraries' worth of habits.
fn sentence(error: &str) -> String {
    let mut letters = error.trim().trim_end_matches('.').chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).chain(['.']).collect()
}

impl Workspace {
    /// A move that will be tried again keeps its warning until it works. One this server
    /// can never do is reported once and given up on, so it is shown until dismissed.
    pub(super) fn report_move_failure(
        &mut self,
        account: &str,
        failure: Option<mailstronaut_mail::imap::Error>,
    ) {
        use mailstronaut_mail::imap::Error;
        match failure {
            None | Some(Error::MoveUnavailable) => {
                self.sync.errors.remove(account);
            }
            Some(error) => {
                self.sync.errors.insert(
                    account.to_owned(),
                    crate::mail_sync::Failure {
                        message: format!("A message could not be moved. {error}."),
                        retry_after: None,
                    },
                );
            }
        }
    }

    pub(super) fn sync_alert(&self, cx: &Context<Self>) -> impl IntoElement {
        div().when_some(self.sync.errors.iter().next(), |view, (account, error)| {
            let name = self
                .declaration
                .active()
                .and_then(|config| config.accounts.iter().find(|item| &item.id == account))
                .map_or_else(|| account.clone(), |item| self.account_label(item));
            let mut message = sentence(&error.message);
            if let Some(delay) = error.retry_after {
                _ = write!(message, " Trying again in {} s.", delay.as_secs());
            }
            if self.sync.errors.len() > 1 {
                message.push_str(" More accounts need attention.");
            }
            let dismiss = account.clone();
            let retry = account.clone();
            view.p_2()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Alert::warning(format!("sync-error-{account}"), message)
                        .title(name.clone())
                        .text_color(cx.theme().foreground)
                        .w_0()
                        .min_w_0()
                        .flex_1()
                        .on_close(cx.listener(move |this, _, _, cx| {
                            this.sync.errors.remove(&dismiss);
                            cx.notify();
                        })),
                )
                .child(
                    // An icon leaves the message enough width for whole sentences.
                    Button::new(format!("retry-sync-{account}"))
                        .icon(AssetIcon::RefreshCw)
                        .ghost()
                        .tooltip("Retry")
                        .accessibility_label(format!("Retry sync for {name}"))
                        .disabled(self.sync.running.contains(account))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sync_session.read(cx).retry(&retry);
                        })),
                )
        })
    }

    pub(super) fn permanent_move_alert(&self, cx: &Context<Self>) -> impl IntoElement {
        div().when_some(self.move_warnings.iter().next(), |view, (account, context)| {
            let (id, context) = (account.clone(), context.clone());
            let name = self.declaration.active().and_then(|config| config.accounts.iter().find(|item| &item.id == account))
                .map_or(account.as_str(), |item| item.display_name.as_str());
            view.child(Alert::warning(format!("move-refused-{account}"),
                "This mail server cannot safely move a single message. The message stayed in its original folder.")
                .title(name.to_owned())
                .on_close(cx.listener(move |this, _, window, cx| {
                    this.dismiss_move_warning(id.clone(), context.clone(), window, cx);
                })))
        })
    }

    fn dismiss_move_warning(
        &self,
        account: String,
        context: String,
        window: &Window,
        cx: &Context<Self>,
    ) {
        let Some(handle) = self.handle() else { return };
        let revision = self.declaration.revision();
        let job = self
            .runtime
            .spawn(async move { handle.dismiss_move_warning(account, context).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if revision == this.declaration.revision() {
                    if matches!(result, Ok(Ok(()))) {
                        this.refresh_rows(window, cx);
                    } else {
                        this.status = "Unable to dismiss the move warning.".into();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}
