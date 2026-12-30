//! What stands where in the window.

use gpui::assets::IconName as AssetIcon;
use gpui::base::{
    StyledExt as _,
    actions::{SelectFirst, SelectLast, SelectPageDown, SelectPageUp},
};
use gpui::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyTitle},
    input::Input,
    label::Label,
    list::List,
    menu::ContextMenuExt as _,
    popover::Popover,
    resizable::{h_resizable, resizable_panel, v_resizable},
    separator::Separator,
    sidebar::COLLAPSED_WIDTH,
};
use gpui::{
    Action, App, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Render, Styled, Window, div, prelude::FluentBuilder as _, px,
};

use super::{
    ComposeMessage, Folders, Layout, Opened, RefreshCache, View, Workspace,
    panes::{LIST_ABOVE, NAMES},
    shift::Pane,
};
use crate::{
    keymap::hint,
    mailbox::{Jump, jump},
};

impl Workspace {
    fn shown(&self, layout: Layout, window: &Window, cx: &Context<Self>) -> gpui::AnyElement {
        let page = match self.view {
            View::Mail => return self.mailbox(layout, window, cx).into_any_element(),
            View::Compose if self.composer.read(cx).has_bars(layout) => {
                let page = self.composer.clone();
                let page = self
                    .shift
                    .draw(Pane::Page, Some(crate::look::sky(cx)), page);
                return page.into_any_element();
            }
            View::Settings => self.account_settings(cx).into_any_element(),
            View::Compose => self.composer.clone().into_any_element(),
            View::Reminders => self.reminders.clone().into_any_element(),
        };
        let page = self.page(layout, page, cx);
        self.shift
            .draw(Pane::Page, Some(crate::look::sky(cx)), page)
            .into_any_element()
    }

    /// A page that is not the mail, below its own top.
    fn page(&self, layout: Layout, page: impl IntoElement, cx: &Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(crate::look::sky(cx))
            .child(self.page_head(layout, cx))
            .child(div().flex_1().min_h_0().child(page))
    }

    fn mailbox(&self, layout: Layout, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        if let Some(error) = &self.startup_error {
            let problem = Empty::new()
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
                );
            return self.page(layout, problem, cx).into_any_element();
        }
        if self.covers_list(layout, cx) {
            let list = if self.enters() {
                Some(self.list_parts(window, cx).into_any_element())
            } else {
                let left = self.shift.before().map(|_| self.list_parts(window, cx));
                left.and_then(|list| Some(self.shift.left(Pane::List, list)?.into_any_element()))
            };
            return div()
                .relative()
                .size_full()
                .children(list.map(|list| div().absolute().inset_0().child(list)))
                .child(self.message_pane(window, cx))
                .into_any_element();
        }
        if self.open.row.is_none() || layout.opened == Opened::Over {
            return self.list_pane(window, cx).into_any_element();
        }
        if layout.opened == Opened::Below {
            return self
                .shift
                .lines(v_resizable("mail-rows"))
                .child(
                    resizable_panel()
                        .size(LIST_ABOVE)
                        .size_range(px(160.)..px(600.))
                        .fixed()
                        .child(self.list_pane(window, cx)),
                )
                .child(resizable_panel().child(self.message_beside(window, cx)))
                .into_any_element();
        }
        // Each kind of row has a width of its own, which one may change.
        let (name, least) = if layout.short {
            ("mail-panes-short", px(460.))
        } else {
            ("mail-panes", px(300.))
        };
        self.shift
            .lines(h_resizable(name))
            .child(
                resizable_panel()
                    .size(layout.list())
                    .size_range(least..px(720.))
                    .fixed()
                    .child(self.list_pane(window, cx)),
            )
            .child(resizable_panel().child(self.message_beside(window, cx)))
            .into_any_element()
    }

    fn list_pane(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let behind = crate::look::page(cx).into();
        self.shift
            .draw(Pane::List, Some(behind), self.list_parts(window, cx))
    }

    fn message_pane(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let behind = crate::look::sky(cx);
        self.shift
            .draw(Pane::Page, Some(behind), self.message_part(window))
    }

    /// The open message in a place of its own, over the rows that were there when it comes.
    fn message_beside(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .when(self.enters(), |place| {
                place.child(div().absolute().inset_0().child(self.before_part(window)))
            })
            .child(self.message_pane(window, cx))
    }

    fn compose_button(&self, written: bool, cx: &Context<Self>) -> Button {
        let unready = self.accounts.is_empty() || !self.composer.read(cx).has_store();
        // Only one button matters most, and while something is written that is Send.
        let main = match self.view {
            View::Mail => !self.answering(cx),
            View::Compose => !self.composer.read(cx).has_draft(),
            View::Settings => false,
            View::Reminders => true,
        };
        Button::new("compose")
            .map(|button| {
                if main {
                    button.primary()
                } else {
                    button.outline()
                }
            })
            .icon(AssetIcon::SquarePen)
            .accessibility_label("Compose")
            .when(written, |button| button.label("Compose").flex_1())
            .tooltip(hint("Compose", &ComposeMessage, cx))
            .disabled(unready)
            .when(main && !unready, |button| {
                Styled::shadow(button, crate::look::glow(cx))
            })
            .on_click(cx.listener(|this, _, window, cx| this.compose(window, cx)))
    }

    fn refresh_button(&self, cx: &Context<Self>) -> Button {
        let updated = self
            .updated()
            .map_or_else(String::new, |updated| format!(" · {updated}"));
        Button::new("refresh")
            .ghost()
            .icon(AssetIcon::RefreshCw)
            .accessibility_label("Check for mail")
            .tooltip(format!(
                "{}{updated}",
                hint("Check for mail", &RefreshCache, cx)
            ))
            .loading(self.sync.requested)
            .on_click(cx.listener(|this, _, window, cx| this.sync_now(window, cx)))
    }

    /// The search belongs to the list and stands on top of it.
    pub(super) fn list_head(&self, layout: Layout, cx: &Context<Self>) -> impl IntoElement {
        let last = !self.is_beside(layout);
        let filters = self.filters.clone();
        layout.bar(last).child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1()
                .when(layout.folders == Folders::Menu, |row| {
                    row.child(self.places_button(true, cx))
                        .child(self.compose_button(false, cx))
                })
                .when(layout.folders != Folders::Names, |row| {
                    row.child(self.refresh_button(cx))
                })
                .child(
                    div()
                        .id("mail-search")
                        .flex_1()
                        .min_w_0()
                        .max_w(px(640.))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            Input::new(&self.search)
                                .aria_label("Search mail")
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
                                .selected(self.is_filtered())
                                .tooltip("Search filters")
                                .accessibility_label("Search filters"),
                        )
                        .content(move |_, _, _| filters.clone()),
                )
                .child(self.list_menu(cx))
                .children(self.unread_only(cx))
                // Beside a message there is not room for both.
                .when(
                    !self.found.is_empty() && (last || !self.filter.unread),
                    |row| {
                        row.child(
                            Label::new(self.found.clone())
                                .flex_none()
                                .px_1()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        )
                    },
                ),
        )
    }

    /// The top of a page that is not the mail.
    fn page_head(&self, layout: Layout, cx: &Context<Self>) -> impl IntoElement {
        let row = div().w_full().flex().items_center().gap_1();
        layout.bar(true).child(if layout.folders == Folders::Menu {
            row.child(self.places_button(true, cx))
                .child(self.compose_button(false, cx))
        } else {
            // Settings take the place of the names of the folders.
            row.when(
                self.view == View::Settings && layout.folders == Folders::Names,
                |row| {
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
                },
            )
            .child(div().px_2().font_semibold().child(Label::new(self.place())))
        })
    }

    fn folders_moving(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let behind = crate::look::sky(cx);
        self.shift
            .draw(Pane::Folders, Some(behind), self.folders_part(window))
    }

    /// The folders with what is above them.
    pub(super) fn folders_pane(
        &self,
        layout: Layout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let named = layout.folders == Folders::Names;
        let bar = layout.bar(false).border_color(gpui::transparent_black());
        let pane = div().h_full().flex().flex_col().bg(crate::look::sky(cx));
        if named {
            let commands = div().w_full().flex().items_center().gap_1();
            pane.w_full().child(
                bar.child(
                    commands
                        .child(self.compose_button(true, cx))
                        .child(self.refresh_button(cx)),
                ),
            )
        } else {
            pane.flex_none()
                .border_r_1()
                .border_color(cx.theme().border)
                .child(bar.child(self.places_button(false, cx)))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .justify_center()
                        .child(self.compose_button(false, cx)),
                )
        }
        .child(
            div()
                .flex_1()
                .min_h_0()
                .child(self.sidebar(layout.folders, window, cx)),
        )
    }

    fn jumps<A: Action>(
        to: Jump,
        cx: &Context<Self>,
    ) -> impl Fn(&A, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _: &A, window, cx| {
            this.list.update(cx, |list, cx| jump(list, to, window, cx));
        })
    }

    /// What is below the head of the list.
    pub(super) fn message_list(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let (list, pressed) = (self.list.clone(), self.list.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.sync_alert(cx))
            .child(self.permanent_move_alert(cx))
            .child(self.missing_folder_alert(cx))
            .child(self.older_mail_question(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .key_context("MailRows")
                    .on_action(Self::jumps::<SelectFirst>(Jump::First, cx))
                    .on_action(Self::jumps::<SelectLast>(Jump::Last, cx))
                    .on_action(Self::jumps::<SelectPageDown>(Jump::Down, cx))
                    .on_action(Self::jumps::<SelectPageUp>(Jump::Up, cx))
                    .child(
                        div()
                            .size_full()
                            // What is drawn over it shows its rows on their way.
                            .when(self.list.read(cx).delegate().staged, |list| {
                                list.opacity(0.)
                            })
                            .child(List::new(&self.list).size_full()),
                    )
                    .children(crate::mailbox::stage(self.list.read(cx), window, cx))
                    // The list notes the row that is pressed, and next to the rows there is none.
                    .capture_any_mouse_down(move |event, window, cx| {
                        if event.button == MouseButton::Right {
                            pressed.update(cx, |list, cx| {
                                list.set_right_clicked_index(None, window, cx);
                            });
                        }
                    })
                    // Of the whole list, because a row is another one once new mail arrives.
                    .context_menu(move |menu, _, cx| crate::mailbox::menu(menu, list.read(cx))),
            )
            .when(!self.browse.more && self.can_fetch_older(), |view| {
                view.child(
                    Button::new("fetch-older-mail")
                        .ghost()
                        .label("Fetch older mail")
                        .loading(self.older_fetch.is_some())
                        .disabled(self.older_fetch.is_some())
                        .on_click(cx.listener(|this, _, window, cx| this.fetch_older(window, cx))),
                )
            })
            .children(self.choice_bar(cx))
    }
}

impl Workspace {
    /// The rows follow the room for the list.
    fn shape_rows(&self, layout: Layout, window: &mut Window, cx: &mut Context<Self>) {
        let shape = layout.rows(self.is_beside(layout));
        let open = self.open.row.as_ref();
        let opened = open.map(|_| layout.opened);
        self.list.update(cx, |list, cx| {
            list.delegate_mut().light_up(open, cx.reduce_motion());
            crate::mailbox::reshape(list, shape, opened, open, window, cx);
        });
    }

    /// Whoever draws the list goes on for as long as its rows are on their way.
    pub(super) fn stage_rows(&self, window: &Window, cx: &mut Context<Self>) {
        self.list
            .update(cx, |list, cx| crate::mailbox::set_stage(list, window, cx));
    }

    /// Whether the open message has a place of its own beside the list.
    fn is_beside(&self, layout: Layout) -> bool {
        self.open.row.is_some() && layout.opened == Opened::Beside
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        crate::counts::add(crate::counts::Count::Frame);
        crate::look::see_through(window, cx);
        let foreground = cx.theme().foreground;
        let layout = Layout::of(window);
        let still = cx.reduce_motion();
        let answering = self.answering(cx);
        if self
            .shift
            .follow(layout, window.viewport_size(), answering, still)
        {
            self.entrance.end();
        }
        self.entrance.follow();
        self.shape_rows(layout, window, cx);
        if self.shift.before().is_some() {
            window.request_animation_frame();
        }
        self.let_go(window, cx);
        let page = self.draw_seen(|this| this.shown(layout, window, cx));
        // Settings have a list of pages of their own.
        let folders = if self.view == View::Settings && layout.folders == Folders::Names {
            Folders::Menu
        } else {
            layout.folders
        };
        let gone = self
            .shift
            .before()
            .filter(|_| folders == Folders::Menu && self.view != View::Settings);
        let gone = gone.and_then(|before| {
            let folders = self.folders_pane(before, window, cx).into_any_element();
            self.shift.left(Pane::Folders, folders)
        });
        let sent = (self.view != View::Compose)
            .then(|| {
                self.composer
                    .update(cx, |composer, cx| composer.leaving(window, cx))
            })
            .flatten();
        if sent.is_some() {
            window.request_animation_frame();
        }
        Self::with_actions(div(), cx)
            .size_full()
            .key_context("Mailstronaut")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .when(!crate::look::is_glass(cx), |view| {
                view.bg(cx.theme().background)
            })
            .text_color(foreground)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .children(gone)
                    .map(|view| match folders {
                        Folders::Menu => view.child(page),
                        Folders::Rail => view
                            .flex()
                            .child(
                                div()
                                    .flex_none()
                                    // With the line beside it.
                                    .w(COLLAPSED_WIDTH + px(1.))
                                    .h_full()
                                    .child(self.folders_moving(window, cx)),
                            )
                            .child(div().flex_1().min_w_0().h_full().child(page)),
                        Folders::Names => view.child(
                            self.shift
                                .lines(h_resizable("workspace-panes"))
                                .child(
                                    resizable_panel()
                                        .size(NAMES)
                                        .size_range(px(190.)..px(320.))
                                        .fixed()
                                        .child(self.folders_moving(window, cx)),
                                )
                                .child(resizable_panel().child(page)),
                        ),
                    }),
            )
            .children(self.status_line(cx))
            .children(self.parting(window, cx))
            .children(sent)
    }
}
