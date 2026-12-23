//! The fields of the form.

use gpui::component::{
    input::{InputState, TextareaState},
    searchable_list::SearchableListItem,
    select::SelectState,
};
use gpui::{AppContext as _, Context, Entity, SharedString, Window};

use super::Onboarding;

#[derive(Clone)]
pub(super) struct Choice {
    pub(super) id: &'static str,
    pub(super) label: &'static str,
}

impl SearchableListItem for Choice {
    type Value = &'static str;
    fn title(&self) -> SharedString {
        self.label.into()
    }
    fn value(&self) -> &Self::Value {
        &self.id
    }
}

pub(super) type Menu = Entity<SelectState<Vec<Choice>>>;

pub(super) struct Inputs {
    pub(super) id: Entity<InputState>,
    pub(super) name: Entity<InputState>,
    pub(super) address: Entity<InputState>,
    pub(super) login: Entity<InputState>,
    pub(super) smtp_login: Entity<InputState>,
    pub(super) imap_host: Entity<InputState>,
    pub(super) imap_port: Entity<InputState>,
    pub(super) smtp_host: Entity<InputState>,
    pub(super) smtp_port: Entity<InputState>,
    pub(super) client: Entity<InputState>,
    pub(super) client_secret: Entity<InputState>,
    pub(super) authorization: Entity<InputState>,
    pub(super) token: Entity<InputState>,
    pub(super) scopes: Entity<InputState>,
    pub(super) aliases: Entity<TextareaState>,
    pub(super) ca: Entity<InputState>,
    pub(super) sent: Entity<InputState>,
    pub(super) archive: Entity<InputState>,
    pub(super) trash: Entity<InputState>,
}

impl Inputs {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Onboarding>) -> Self {
        let line =
            |placeholder: &'static str, window: &mut Window, cx: &mut Context<Onboarding>| {
                cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
            };
        let port = |default: &'static str, window: &mut Window, cx: &mut Context<Onboarding>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(default)
                    .step(1.)
                    .min(1.)
                    .max(65535.)
            })
        };
        Self {
            id: line("personal, work, university…", window, cx),
            name: line("Your name", window, cx),
            address: line("you@example.org", window, cx),
            login: line("Defaults to your email address", window, cx),
            smtp_login: line("Uses the provider default", window, cx),
            imap_host: line("imap.example.org", window, cx),
            imap_port: port("993", window, cx),
            smtp_host: line("smtp.example.org", window, cx),
            smtp_port: port("587", window, cx),
            client: line("Registered public desktop client ID", window, cx),
            client_secret: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Only if the provider issued one")
            }),
            authorization: line("https://identity.example.org/authorize", window, cx),
            token: line("https://identity.example.org/token", window, cx),
            scopes: line("Space-separated mail scopes", window, cx),
            aliases: cx.new(|cx| TextareaState::new(window, cx)),
            ca: line("System trust store", window, cx),
            sent: line("Discovered from the server", window, cx),
            archive: line("Discovered from the server", window, cx),
            trash: line("Discovered from the server", window, cx),
        }
    }
}
