//! A colour for each account, met again wherever the account is named. It only ever stands beside
//! the name, so nothing is lost on who does not see it.

use gpui::component::ActiveTheme as _;
use gpui::{App, BorrowAppContext as _, Global, Hsla, IntoElement, Styled as _, div, px};

#[derive(Default)]
struct Accounts(Vec<String>);

impl Global for Accounts {}

/// Give out the colours in the order in which the accounts are configured.
pub fn know(accounts: &[String], cx: &mut App) {
    cx.update_default_global(|known: &mut Accounts, _| known.0 = accounts.to_vec());
}

pub fn of(account: &str, cx: &App) -> Hsla {
    let place = cx
        .try_global::<Accounts>()
        .and_then(|known| known.0.iter().position(|id| id == account));
    place.map_or_else(
        || cx.theme().muted_foreground,
        |place| crate::look::account(place, cx),
    )
}

/// To stand before the name of an account.
pub fn dot(account: &str, cx: &App) -> impl IntoElement + use<> {
    div()
        .flex_none()
        .size(px(6.))
        .rounded_full()
        .bg(of(account, cx))
}
