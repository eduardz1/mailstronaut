//! What can be done with the open conversation.

use crate::mailbox::Row;
use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
    separator::Separator,
    toolbar::{Toolbar, ToolbarGroup},
};
use gpui::{
    Context, IntoElement, ParentElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
};
use mailstronaut_core::{reminders::When, reply::Kind, store::folders::FolderRole};
use mailstronaut_mail::imap::FlagChange;

use super::super::{
    Archive, Forward, Layout, ReaderMode, Reply, ReplyAll, Spam, ToggleRead, ToggleStar, Trash,
    Workspace,
};
use crate::keymap::hint;

impl Workspace {
    fn command(
        &self,
        id: &'static str,
        icon: AssetIcon,
        name: &'static str,
        hint: gpui::SharedString,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .ghost()
            .icon(icon)
            .accessibility_label(name)
            .tooltip(hint)
            .disabled(self.demo)
            .on_click(cx.listener(move |this, _, window, cx| run(this, window, cx)))
    }

    fn star_control(&self, starred: bool, cx: &Context<Self>) -> Button {
        Button::new("toggle-star")
            .ghost()
            .map(|button| {
                if starred {
                    button.icon(
                        gpui::component::Icon::new(IconName::StarFill)
                            .text_color(cx.theme().warning),
                    )
                } else {
                    button.icon(AssetIcon::Star)
                }
            })
            .accessibility_label(if starred { "Unstar" } else { "Star" })
            .tooltip(hint(
                if starred { "Unstar" } else { "Star" },
                &ToggleStar,
                cx,
            ))
            .disabled(self.demo)
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_flag(FlagChange::Starred, window, cx);
            }))
    }

    fn state_controls(&self, row: &Row, cx: &Context<Self>) -> ToolbarGroup {
        let flag = |change: FlagChange| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.toggle_flag(change, window, cx);
            }
        };
        ToolbarGroup::new("message-state")
            .label("Message state")
            .with_size(gpui::component::Size::Medium)
            .content(self.remind_control(row, cx))
            .child(if row.seen {
                self.command(
                    "toggle-read",
                    AssetIcon::Mail,
                    "Mark unread",
                    hint("Mark unread", &ToggleRead, cx),
                    flag(FlagChange::Seen),
                    cx,
                )
            } else {
                self.command(
                    "toggle-read",
                    AssetIcon::MailOpen,
                    "Mark read",
                    hint("Mark read", &ToggleRead, cx),
                    flag(FlagChange::Seen),
                    cx,
                )
            })
            .child(self.star_control(row.starred, cx))
    }

    fn move_controls(&self, cx: &Context<Self>) -> ToolbarGroup {
        let relocate = |role: FolderRole| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                let rows = this.open.row.clone().into_iter().collect();
                this.move_to_role(rows, role, window, cx);
            }
        };
        let judge = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.judge(this.open.row.clone().into_iter().collect(), window, cx);
        };
        let (spam, name) = self.verdict();
        let judging = if self.shows_junk() {
            "Not junk: move the conversation to Inbox"
        } else {
            "Move the conversation to Junk"
        };
        ToolbarGroup::new("message-move")
            .label("Move")
            .with_size(gpui::component::Size::Medium)
            .child(self.command(
                "archive",
                AssetIcon::Archive,
                "Archive",
                hint("Archive the conversation", &Archive, cx),
                relocate(FolderRole::Archive),
                cx,
            ))
            .child(self.command(
                "trash",
                AssetIcon::Trash,
                "Trash",
                hint("Move the conversation to Trash", &Trash, cx),
                relocate(FolderRole::Trash),
                cx,
            ))
            .child(self.command("spam", spam, name, hint(judging, &Spam, cx), judge, cx))
            .content(div().flex_none().child(self.move_picker_control(false)))
    }

    pub(super) fn reader_toolbar(
        &self,
        row: &Row,
        layout: Layout,
        covering: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let unavailable = self.open.message.is_none() || self.demo;
        let respond = |kind: Kind| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.respond(kind, window, cx);
            }
        };
        let roomy = layout.answers_above();
        let line = |bar: Toolbar| {
            if roomy {
                bar.content(Separator::vertical().h_4().mx_1())
            } else {
                bar
            }
        };
        let respond = roomy.then(|| {
            ToolbarGroup::new("message-respond")
                .label("Respond")
                .with_size(gpui::component::Size::Medium)
                .child(
                    self.command(
                        "reply",
                        AssetIcon::Reply,
                        "Reply",
                        hint("Reply", &Reply, cx),
                        respond(Kind::Reply),
                        cx,
                    )
                    .disabled(unavailable),
                )
                .child(
                    self.command(
                        "reply-all",
                        AssetIcon::ReplyAll,
                        "Reply all",
                        hint("Reply all", &ReplyAll, cx),
                        respond(Kind::ReplyAll),
                        cx,
                    )
                    .disabled(unavailable),
                )
                .child(
                    self.command(
                        "forward",
                        AssetIcon::Forward,
                        "Forward",
                        hint("Forward", &Forward, cx),
                        respond(Kind::Forward),
                        cx,
                    )
                    .disabled(unavailable),
                )
        });
        Toolbar::new("message-actions")
            .w_full()
            .content(Self::back_button(covering, cx))
            .when(covering, |bar| {
                bar.child(self.step_button(false, cx))
                    .child(self.step_button(true, cx))
            })
            .map(line)
            .when_some(respond, |bar, respond| bar.content(respond).map(line))
            .content(self.move_controls(cx))
            .map(line)
            .content(self.state_controls(row, cx))
            .content(div().flex_1())
            .content(
                ToolbarGroup::new("message-more")
                    .label("More")
                    .with_size(gpui::component::Size::Medium)
                    .content(div().children(self.link_menu(cx)))
                    .content(self.more_menu(cx)),
            )
    }

    fn remind_control(&self, row: &Row, cx: &Context<Self>) -> impl IntoElement + use<> {
        let scheduled = self
            .reminders
            .read(cx)
            .is_scheduled(&row.account, row.id, cx);
        let name = if scheduled {
            "Reminder set"
        } else {
            "Remind me"
        };
        let button = Button::new("remind-me")
            .ghost()
            .icon(if scheduled {
                AssetIcon::AlarmClockCheck
            } else {
                AssetIcon::AlarmClock
            })
            .selected(scheduled)
            .accessibility_label(name)
            .tooltip(name);
        self.remind_menu(button, cx)
    }

    /// When to be reminded of the open message, under any button.
    pub(in crate::workspace) fn remind_menu(
        &self,
        button: Button,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let workspace = cx.entity().downgrade();
        button.disabled(self.demo).dropdown_menu(move |menu, _, _| {
            let preset =
                |menu: gpui::component::menu::PopupMenu, label: &'static str, when: When| {
                    let workspace = workspace.clone();
                    menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        _ = workspace.update(cx, |this, cx| this.remind_open(&when, window, cx));
                    }))
                };
            let menu = preset(menu, "In one hour", When::Hour);
            let menu = preset(menu, "This evening", When::Evening);
            let menu = preset(menu, "Tomorrow morning", When::Tomorrow);
            let workspace = workspace.clone();
            menu.item(
                PopupMenuItem::new("Pick a time…").on_click(move |_, window, cx| {
                    _ = workspace.update(cx, |this, cx| {
                        if let Some(row) = &this.open.row {
                            let (account, id) = (row.account.clone(), row.id);
                            this.reminders.update(cx, |reminders, cx| {
                                reminders.ask_custom(account, id, window, cx);
                            });
                        }
                    });
                }),
            )
        })
    }

    /// Commands few people need often enough for a button of their own.
    fn more_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        let workspace = cx.entity().downgrade();
        let plain = self.open.mode == ReaderMode::Text;
        let formatted = self.has_page();
        // Mail in the reader's own language has no line that offers this.
        let languages = if self.offers_translation() {
            Vec::new()
        } else {
            self.readable_in().map_or_else(Vec::new, |(_, to)| to)
        };
        Button::new("message-more-menu")
            .ghost()
            .icon(AssetIcon::Ellipsis)
            .accessibility_label("More")
            .tooltip("More")
            .dropdown_menu(move |menu, _, _| {
                let menu = languages.iter().fold(menu, |menu, to| {
                    let (workspace, to) = (workspace.clone(), to.clone());
                    let label = format!("Translate to {}", crate::languages::name(&to));
                    menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        _ = workspace.update(cx, |this, cx| this.translate_to(&to, window, cx));
                    }))
                });
                let sorted = workspace.clone();
                let menu = menu.item(PopupMenuItem::new("Sort mail like this…").on_click(
                    move |_, window, cx| {
                        _ = sorted.update(cx, |this, cx| this.sort_like_open(window, cx));
                    },
                ));
                if !formatted {
                    return menu;
                }
                let workspace = workspace.clone();
                menu.item(
                    PopupMenuItem::new("View as plain text")
                        .checked(plain)
                        .on_click(move |_, window, cx| {
                            _ = workspace.update(cx, |this, cx| {
                                if plain {
                                    this.present_html(cx);
                                } else {
                                    this.focus_reader(window, cx);
                                }
                            });
                        }),
                )
            })
    }
}
