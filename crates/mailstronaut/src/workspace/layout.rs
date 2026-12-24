//! What stands where in the window.

use gpui::assets::IconName as AssetIcon;
use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, TitleBar,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
    input::Input,
    popover::Popover,
    resizable::{h_resizable, resizable_panel},
    separator::Separator,
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Window,
    div, prelude::FluentBuilder as _, px,
};

use super::{Panes, View, Workspace, panes::FOLDERS};
use crate::mailbox::COLUMN;

impl Workspace {
    fn shown(&self, panes: Panes, cx: &Context<Self>) -> gpui::AnyElement {
        let page = match self.view {
            View::Mail => return self.mailbox(panes, cx).into_any_element(),
            View::Settings => self.account_settings(cx).into_any_element(),
            View::Compose => self.composer.clone().into_any_element(),
            View::Reminders => self.reminders.clone().into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.page_head(panes, cx))
            .child(div().flex_1().min_h_0().child(page))
            .into_any_element()
    }

    fn mailbox(&self, panes: Panes, cx: &Context<Self>) -> impl IntoElement {
        if let Some(error) = &self.startup_error {
            let problem = Empty::new()
                .flex_1()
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
                );
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.page_head(panes, cx))
                .child(problem)
                .into_any_element();
        }
        if self.covers_list(panes, cx) {
            return self.reader(panes, cx);
        }
        if !self.beside_list(panes) {
            return self.message_list(panes, true, cx).into_any_element();
        }
        let columns = f32::from(panes.list);
        // Each number of columns has a width of its own, which one can change.
        h_resizable(("mail-panes", usize::from(panes.list)))
            .child(
                resizable_panel()
                    .size(panes.column * columns)
                    .size_range(px(280.)..COLUMN * (columns + 1.))
                    .fixed()
                    .child(self.message_list(panes, false, cx)),
            )
            .child(resizable_panel().child(self.reader(panes, cx)))
            .into_any_element()
    }

    /// The top of a pane. Side by side they are the title bar: each moves the window, and the
    /// last one has the buttons of the window.
    pub(super) fn head(panes: Panes, last: bool) -> TitleBar {
        TitleBar::new()
            .h(panes.head())
            .px_2()
            .rounded_none()
            .window_controls(last)
    }

    /// The top of the folders, or of the only pane beside no folders.
    fn new_mail(&self, panes: Panes, cx: &Context<Self>) -> Vec<Button> {
        vec![
            Button::new("compose")
                .primary()
                .icon(AssetIcon::SquarePen)
                .accessibility_label("Compose")
                .when(panes.folders, |button| button.label("Compose").flex_1())
                .tooltip("Compose · Ctrl+N")
                .disabled(self.accounts.is_empty() || !self.composer.read(cx).has_store())
                .on_click(cx.listener(|this, _, window, cx| this.compose(window, cx))),
            Button::new("refresh")
                .ghost()
                .icon(AssetIcon::RefreshCw)
                .accessibility_label("Check for mail")
                .tooltip(self.updated().map_or_else(
                    || "Check for mail · Ctrl+R".to_owned(),
                    |updated| format!("Check for mail · Ctrl+R · {updated}"),
                ))
                .loading(self.sync.requested)
                .on_click(cx.listener(|this, _, window, cx| this.sync_now(window, cx))),
        ]
    }

    /// What stands at the left of a head where the folders do not fit.
    fn folded(&self, panes: Panes, cx: &Context<Self>) -> Vec<gpui::AnyElement> {
        if panes.folders {
            return Vec::new();
        }
        std::iter::once(self.places_button(cx))
            .chain(
                self.new_mail(panes, cx)
                    .into_iter()
                    .map(IntoElement::into_any_element),
            )
            .collect()
    }

    /// The search belongs to the list and stands on top of it. In a list as wide as the window
    /// there is room beside it for what can be done with several conversations.
    fn list_head(&self, panes: Panes, alone: bool, cx: &Context<Self>) -> impl IntoElement {
        let filters = self.filters.clone();
        Self::head(panes, alone).bg(cx.theme().background).child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1()
                .children(self.folded(panes, cx))
                .child(
                    div()
                        .id("mail-search")
                        .flex_1()
                        .min_w_0()
                        .max_w(px(480.))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            Input::new(&self.search)
                                .cleanable(true)
                                // Beside a message in half a window there is only room for words.
                                .when(alone || panes.folders, |input| {
                                    input.prefix(Icon::new(IconName::Search).small())
                                }),
                        ),
                )
                .child(
                    Popover::new("mail-search-filters")
                        .trigger(
                            Button::new("search-filters")
                                .ghost()
                                .icon(AssetIcon::ListFilter)
                                .selected(!self.filter.is_empty())
                                .tooltip("Search filters")
                                .accessibility_label("Search filters"),
                        )
                        .content(move |_, _, _| filters.clone()),
                )
                .when(alone && !panes.single(), |row| {
                    let tools = self.choice_tools(cx).map(IntoElement::into_any_element);
                    let older = || self.older_button(cx).map(IntoElement::into_any_element);
                    let end = tools.or_else(older);
                    row.children(end.map(|end| div().ml_auto().flex_none().child(end)))
                }),
        )
    }

    /// After everything that is on this computer.
    fn older_button(&self, cx: &Context<Self>) -> Option<Button> {
        let loading = self.list.read(cx).delegate().loading;
        (!self.browse.more && self.can_fetch_older()).then(|| {
            Button::new("fetch-older-mail")
                .ghost()
                .label("Fetch older mail")
                .loading(self.older_fetch.is_some())
                .disabled(loading || self.older_fetch.is_some())
                .on_click(cx.listener(|this, _, window, cx| this.fetch_older(window, cx)))
        })
    }

    /// The top of a page that is not the mail.
    fn page_head(&self, panes: Panes, cx: &Context<Self>) -> impl IntoElement {
        Self::head(panes, true).child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_1()
                .children(self.folded(panes, cx))
                .when(panes.folders, |row| {
                    row.when(self.view == View::Settings, |row| {
                        row.child(
                            Button::new("leave-settings")
                                .ghost()
                                .icon(AssetIcon::ArrowLeft)
                                .label("Back to mail")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.navigate(this.scope.clone(), window, cx);
                                })),
                        )
                        .child(Separator::vertical().h_4().mx_1())
                    })
                    .child(
                        div()
                            .px_2()
                            .font_semibold()
                            .child(gpui::component::label::Label::new(self.place())),
                    )
                }),
        )
    }

    /// The folders with what is above and below them.
    fn folders_pane(
        &self,
        panes: Panes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                Self::head(panes, false)
                    .border_color(cx.theme().sidebar)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children(self.new_mail(panes, cx)),
                    ),
            )
            .child(div().flex_1().min_h_0().child(self.sidebar(window, cx)))
    }

    fn message_list(&self, panes: Panes, alone: bool, cx: &Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.list_head(panes, alone, cx))
            .child(self.sync_alert(cx))
            .child(self.permanent_move_alert(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .key_context("MailRows")
                    .child(self.columns.clone()),
            )
            .children(self.older_button(cx).filter(|_| !alone || panes.single()))
            // Above the list it would push the next row to choose away from the pointer.
            .children(panes.single().then(|| self.choice_bar(cx)).flatten())
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let foreground = cx.theme().foreground;
        let panes = Panes::of(window);
        let beside = self.beside_list(panes);
        self.columns
            .update(cx, |columns, _| columns.beside_message = beside);
        let page = self.shown(panes, cx);
        Self::with_actions(div(), cx)
            .size_full()
            .key_context("Mailstronaut")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .bg(background)
            .text_color(foreground)
            .child(div().flex_1().min_h_0().map(|view| {
                // Settings have a list of pages of their own.
                if !panes.folders || self.view == View::Settings {
                    return view.child(page);
                }
                view.child(
                    h_resizable("workspace-panes")
                        .child(
                            resizable_panel()
                                .size(FOLDERS)
                                .size_range(px(190.)..px(320.))
                                .fixed()
                                .child(self.folders_pane(panes, window, cx)),
                        )
                        .child(resizable_panel().child(page)),
                )
            }))
            .children(self.status_line(cx))
    }
}
