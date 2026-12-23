//! What stands where in the window.

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
    input::Input,
    list::List,
    popover::Popover,
    resizable::{h_resizable, resizable_panel},
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Window,
    div, prelude::FluentBuilder as _, px,
};

use super::{Panes, View, Workspace};

impl Workspace {
    fn shown(&self, panes: Panes, cx: &Context<Self>) -> gpui::AnyElement {
        match self.view {
            View::Accounts => self.account_settings(cx).into_any_element(),
            View::Inbox => self.mailbox(panes, cx).into_any_element(),
            View::Compose => self.composer.clone().into_any_element(),
            View::Reminders => self.reminders.clone().into_any_element(),
        }
    }

    fn mailbox(&self, panes: Panes, cx: &Context<Self>) -> impl IntoElement {
        if let Some(error) = &self.startup_error {
            return Empty::new()
                .size_full()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("Local mail unavailable"))
                        .description(EmptyDescription::new().child(error.clone())),
                )
                .content(
                    EmptyContent::new().child(
                        Button::new("retry-mail-store")
                            .label("Retry")
                            .accessibility_label("Retry opening local mail")
                            .loading(self.loading_config)
                            .disabled(self.loading_config || self.preferences.read(cx).busy())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.load_configuration(window, cx);
                            })),
                    ),
                )
                .into_any_element();
        }
        if self.covers_list(panes, cx) {
            return self.reader(panes, cx);
        }
        if panes == Panes::One {
            return self.message_list(cx).into_any_element();
        }
        h_resizable("mail-panes")
            .child(
                resizable_panel()
                    .size(px(380.))
                    .size_range(px(280.)..px(640.))
                    .fixed()
                    .child(self.message_list(cx)),
            )
            .child(resizable_panel().child(self.reader(panes, cx)))
            .into_any_element()
    }

    fn top_bar(&self, panes: Panes, cx: &Context<Self>) -> impl IntoElement {
        let filters = self.filters.clone();
        let row = div()
            .size_full()
            .flex()
            .items_center()
            .gap_2()
            .pr_2()
            .when(panes != Panes::Three, |row| {
                row.child(self.places_button(cx))
            })
            .child(
                Button::new("compose")
                    .primary()
                    .icon(AssetIcon::SquarePen)
                    .accessibility_label("Compose")
                    .when(panes != Panes::One, |button| button.label("Compose"))
                    // As wide as the folders below it.
                    .when(panes == Panes::Three, |button| button.w(px(186.)))
                    .tooltip("Compose · Ctrl+N")
                    .disabled(self.accounts.is_empty() || !self.composer.read(cx).has_store())
                    .on_click(cx.listener(|this, _, window, cx| this.compose(window, cx))),
            )
            .child(
                div()
                    .id("mail-search")
                    .flex_1()
                    .min_w_0()
                    .max_w(px(640.))
                    .when(panes == Panes::Three, gpui::Styled::pl_3)
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Input::new(&self.search)
                            .cleanable(true)
                            .prefix(gpui::component::Icon::new(IconName::Search).small()),
                    ),
            )
            .child(
                Popover::new("mail-search-filters")
                    .trigger(
                        Button::new("search-filters")
                            .ghost()
                            .icon(AssetIcon::ListFilter)
                            .selected(!self.filter.is_empty())
                            .when(!self.filter.is_empty(), |button| button.label("Filtered"))
                            .tooltip("Search filters")
                            .accessibility_label("Search filters"),
                    )
                    .content(move |_, _, _| filters.clone()),
            )
            .child(div().flex_1())
            .child(
                Button::new("refresh")
                    .ghost()
                    .icon(AssetIcon::RefreshCw)
                    .accessibility_label("Check for mail")
                    .tooltip("Check for mail · Ctrl+R")
                    .loading(self.sync.requested)
                    .on_click(cx.listener(|this, _, window, cx| this.sync_now(window, cx))),
            )
            .child(
                Button::new("appearance")
                    .ghost()
                    .icon(AssetIcon::SunMoon)
                    .accessibility_label("Toggle light and dark appearance")
                    .tooltip("Toggle appearance · Ctrl+Shift+D")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_appearance(window, cx);
                    })),
            );
        gpui::component::TitleBar::new().h(px(52.)).child(row)
    }

    fn message_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let loading = self.list.read(cx).delegate().loading;
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.sync_alert(cx))
            .child(self.permanent_move_alert(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(List::new(&self.list).size_full()),
            )
            .when(!self.browse.more && self.can_fetch_older(), |view| {
                view.child(
                    Button::new("fetch-older-mail")
                        .ghost()
                        .label("Fetch older mail")
                        .loading(self.older_fetch.is_some())
                        .disabled(loading || self.older_fetch.is_some())
                        .on_click(cx.listener(|this, _, window, cx| this.fetch_older(window, cx))),
                )
            })
            // Above the list it would push the next row to choose away from the pointer.
            .children(self.choice_bar(cx))
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let foreground = cx.theme().foreground;
        let panes = Panes::of(window);
        let page = self.shown(panes, cx);
        Self::with_actions(div(), cx)
            .size_full()
            .key_context("Mailstronaut")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .bg(background)
            .text_color(foreground)
            .child(self.top_bar(panes, cx))
            .child(div().flex_1().min_h_0().map(|view| {
                if panes != Panes::Three {
                    return view.child(page);
                }
                view.child(
                    h_resizable("workspace-panes")
                        .child(
                            resizable_panel()
                                .size(px(210.))
                                .size_range(px(190.)..px(320.))
                                .fixed()
                                .child(self.sidebar(window, cx)),
                        )
                        .child(resizable_panel().child(page)),
                )
            }))
            // The composer says what became of the draft in a line of its own.
            .when(self.view != View::Compose, |view| {
                view.child(self.status_line(cx))
            })
    }
}
