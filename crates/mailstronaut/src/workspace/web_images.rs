//! Images on the web that the open message shows: loaded when the reader asks for them, or allowed
//! them for the sender or for the website they are on.

use std::{
    collections::{BTreeSet, HashSet},
    sync::Arc,
};

use gpui::assets::IconName as AssetIcon;
use gpui::base::StyledExt as _;
use gpui::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _, DropdownButton},
    label::Label,
    menu::{PopupMenu, PopupMenuItem},
    setting::{SelectIndex, SettingField, SettingGroup, SettingItem, SettingsState},
};
use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use mailstronaut_core::{
    mime::{Mailbox, visible},
    store::folders::FolderRole,
};
use mailstronaut_mail::web_images::{load, website};
use tokio_util::sync::CancellationToken;

use super::{
    ReaderMode, View, Workspace,
    reader::{notice, quiet},
};
use crate::{html_worker::Content, notices::say};

const LEFT_OUT: &str = "Images from the web were left out.";

/// What became of the images of one message.
#[derive(Default)]
pub(super) struct WebImages {
    /// Whether those that are allowed were asked for.
    begun: bool,
    /// Addresses that are not offered again.
    asked: HashSet<String>,
    /// Going on, and whether the reader pressed for it.
    loading: Option<(CancellationToken, bool)>,
    /// The message with the images that arrived.
    content: Option<Arc<Content>>,
}

impl WebImages {
    pub(super) const fn content(&self) -> Option<&Arc<Content>> {
        self.content.as_ref()
    }

    pub(super) fn cancel(&self) {
        if let Some((cancel, _)) = &self.loading {
            cancel.cancel();
        }
    }
}

/// The sender whose mail can be allowed to load images: one, with an address.
fn sender(from: &[Mailbox]) -> Option<String> {
    let [Mailbox { address, .. }] = from else {
        return None;
    };
    let address = address.as_deref()?.trim().to_lowercase();
    address.contains('@').then_some(address)
}

fn allowed(sources: &BTreeSet<String>, sender: Option<&str>, image: &str) -> bool {
    !sources.is_empty()
        && (sender.is_some_and(|sender| sources.contains(sender))
            || website(image).is_some_and(|website| sources.contains(&website)))
}

impl Workspace {
    fn image_sender(&self) -> Option<String> {
        sender(&self.open.message.as_ref()?.headers.from)
    }

    /// Where mail is often not from whom it says.
    fn in_junk(&self) -> bool {
        self.shown_folder()
            .is_some_and(|folder| folder.role == Some(FolderRole::Junk))
    }

    /// The images of the open message that nobody asked for yet, and that are allowed or not.
    fn unasked_images(&self, wanted: bool, cx: &Context<Self>) -> Vec<String> {
        let sender = self.image_sender();
        let junk = self.in_junk();
        let mut images = self.html_reader.read(cx).web_images().to_vec();
        images.retain(|image| {
            !self.open.web_images.asked.contains(image)
                && wanted == (!junk && allowed(&self.image_sources, sender.as_deref(), image))
        });
        images
    }

    /// Whether there is something to offer. What is allowed is not, before it was tried.
    fn images_left_out(&self, cx: &Context<Self>) -> bool {
        let images = self.html_reader.read(cx).web_images();
        let state = &self.open.web_images;
        if state.begun || self.image_sources.is_empty() {
            images.iter().any(|image| !state.asked.contains(image))
        } else {
            !self.unasked_images(false, cx).is_empty()
        }
    }

    /// Shown only for a message with images that were left out.
    pub(super) fn web_images_line(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let loading = self.open.web_images.loading.as_ref();
        let pressed = loading.is_some_and(|(_, pressed)| *pressed);
        let offered = self.open.mode == ReaderMode::Html
            && !self.demo
            && (pressed || self.images_left_out(cx));
        if !offered {
            return None;
        }
        let load = Button::new("load-web-images")
            .label(if loading.is_some() {
                "Loading images…"
            } else {
                "Load images"
            })
            .tooltip("The sender can see that you opened this message, and your network address")
            .on_click(cx.listener(|this, _, window, cx| {
                let images = this.html_reader.read(cx).web_images().to_vec();
                this.load_images(images, true, window, cx);
            }));
        let workspace = cx.entity().downgrade();
        let load = DropdownButton::new("web-images-choices")
            .button(load)
            .ghost()
            .small()
            .disabled(loading.is_some())
            .menu_accessibility_label("More choices for images")
            .dropdown_menu(move |menu, _, cx| {
                let Some(this) = workspace.upgrade() else {
                    return menu;
                };
                this.update(cx, |this, cx| this.image_choices(menu, cx))
            });
        Some(notice(
            quiet(AssetIcon::Image, cx),
            div()
                .id("web-images")
                .role(Role::Note)
                .aria_label(LEFT_OUT)
                .child(Label::new(LEFT_OUT).text_sm().font_medium()),
            div().child(load),
            cx,
        ))
    }

    /// What can be allowed for good.
    fn image_choices(&self, mut menu: PopupMenu, cx: &Context<Self>) -> PopupMenu {
        let mut websites = Vec::new();
        for image in self.html_reader.read(cx).web_images().iter() {
            let new = website(image).filter(|website| !websites.contains(website));
            websites.extend(new.filter(|website| !self.image_sources.contains(website)));
        }
        let sender = self
            .image_sender()
            .filter(|sender| !self.image_sources.contains(sender));
        let sender =
            sender.map(|sender| (format!("In all mail from {}", visible(&sender)), sender));
        let websites = websites
            .into_iter()
            .map(|website| (format!("From {website}, in all mail"), website));
        let mut choices = sender.into_iter().chain(websites).peekable();
        // Whoever it says it is from.
        if self.in_junk() {
            menu = menu
                .label("Images in Junk never load by themselves")
                .separator();
        } else if choices.peek().is_some() {
            menu = menu.label("Always load images");
            for (label, source) in choices {
                menu = menu.item(PopupMenuItem::new(label).on_click(cx.listener(
                    move |this, _, window, cx| this.always_load(source.clone(), window, cx),
                )));
            }
            menu = menu.separator();
        }
        menu.item(
            PopupMenuItem::new("Allowed senders and websites…").on_click(cx.listener(
                |this, _, window, cx| {
                    this.show_view(View::Settings, window, cx);
                    let settings = cx.new(|cx| SettingsState::new(window, cx));
                    let group = SelectIndex {
                        page_ix: 0,
                        group_ix: Some(super::configuration::IMAGES_GROUP),
                    };
                    settings.update(cx, |state, cx| state.set_selected_index(group, cx));
                    this.settings_place = Some(settings);
                },
            )),
        )
        .max_w(px(520.))
        .scrollable(true)
    }

    fn always_load(&mut self, source: String, window: &mut Window, cx: &mut Context<Self>) {
        let text = format!(
            "Images from {} now always load. Settings lists what you allowed.",
            visible(&source)
        );
        say(text, window, cx);
        self.allow_images(source, true, window, cx);
        self.load_images(self.unasked_images(true, cx), true, window, cx);
    }

    fn allow_images(&mut self, source: String, allow: bool, window: &Window, cx: &Context<Self>) {
        let Some(handle) = self.handle() else {
            return;
        };
        if allow {
            self.image_sources.insert(source.clone());
        } else {
            self.image_sources.remove(&source);
        }
        let job = self
            .runtime
            .spawn(async move { handle.allow_images(source, allow).await });
        cx.spawn_in(window, async move |this, cx| {
            if !matches!(job.await, Ok(Ok(()))) {
                _ = this.update_in(cx, |this, window, cx| {
                    say(
                        "The allowed senders and websites could not be saved.",
                        window,
                        cx,
                    );
                    this.read_image_sources(window, cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn read_image_sources(&self, window: &Window, cx: &Context<Self>) {
        let Some(handle) = self.handle() else {
            return;
        };
        let job = self
            .runtime
            .spawn(async move { handle.image_sources().await });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(sources)) = job.await {
                _ = this.update(cx, |this, cx| {
                    this.image_sources = sources;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Fetch what is allowed, once the page of the message can be seen.
    pub(super) fn load_allowed_images(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.demo || std::mem::replace(&mut self.open.web_images.begun, true) {
            return;
        }
        self.load_images(self.unasked_images(true, cx), false, window, cx);
    }

    fn load_images(
        &mut self,
        images: Vec<String>,
        pressed: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(message) = self.open.message.clone() else {
            return;
        };
        // Until its page is there, those of the message before are the ones on the screen.
        let early = self.html_reader.read(cx).holding();
        let state = &mut self.open.web_images;
        if early || images.is_empty() || state.loading.is_some() {
            return;
        }
        let cancel = self.lifetime.child_token();
        state.loading = Some((cancel.clone(), pressed));
        state.asked.extend(images.iter().cloned());
        let epoch = self.open.generation;
        let asked = images.clone();
        let job = self
            .runtime
            .spawn(cancel.run_until_cancelled_owned(async move { load(&images).await }));
        cx.spawn_in(window, async move |this, cx| {
            let arrived = job.await.ok().flatten();
            _ = this.update_in(cx, |this, window, cx| {
                // Nothing at all comes from one that was cancelled.
                let Some(mut arrived) = arrived.filter(|_| epoch == this.open.generation) else {
                    return;
                };
                let state = &mut this.open.web_images;
                state.loading = None;
                if arrived.is_empty() {
                    state.asked.retain(|image| !asked.contains(image));
                    if pressed {
                        say("The images could not be loaded.", window, cx);
                    }
                } else {
                    if let Some(Content::WithWebImages(_, before)) = state.content.as_deref() {
                        arrived.extend(before.iter().cloned());
                    }
                    let content = Arc::new(Content::WithWebImages(message, arrived));
                    state.content = Some(content.clone());
                    if this.open.mode == ReaderMode::Html && this.view == View::Mail {
                        this.html_reader
                            .update(cx, |reader, cx| reader.complete(content, cx));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Who and what was allowed, to take it back.
    pub(super) fn image_settings(&self, cx: &Context<Self>) -> SettingGroup {
        const KEYWORDS: [&str; 6] = ["images", "pictures", "remote", "web", "privacy", "tracking"];
        let group = crate::preferences::group()
            .title("Images in mail")
            .description("Images from the web are left out until you load them, because the sender can then see when you opened the message, and your network address. In the menu beside \"Load images\" you can allow a sender or a website for good. Those are listed here. In Junk, nothing loads by itself.");
        if self.image_sources.is_empty() {
            return group.item(
                SettingItem::render(|_, _, _| {
                    Label::new("No sender or website is allowed yet.").text_sm()
                })
                .keywords(KEYWORDS),
            );
        }
        let workspace = cx.entity().downgrade();
        group.items(self.image_sources.iter().map(|source| {
            let (workspace, source) = (workspace.clone(), source.clone());
            let name = visible(&source);
            let field = {
                let name = name.clone();
                SettingField::render(move |_, _, _| {
                    let (workspace, source) = (workspace.clone(), source.clone());
                    Button::new(source.clone())
                        .small()
                        .outline()
                        .label("Remove")
                        .accessibility_label(format!("Remove {name}"))
                        .on_click(move |_, window, cx| {
                            _ = workspace.update(cx, |this, cx| {
                                this.allow_images(source.clone(), false, window, cx);
                                cx.notify();
                            });
                        })
                })
            };
            SettingItem::new(name, field).keywords(KEYWORDS)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_is_allowed_for_its_sender_or_its_website_and_nobody_else() {
        let from = |line: &str| {
            let raw = format!("From: {line}\r\n\r\nHi");
            let message = mailstronaut_core::mime::project(raw.as_bytes()).expect("mail");
            sender(&message.headers.from)
        };
        let news = from("Shop <News@Shop.example.com>");
        assert_eq!(news.as_deref(), Some("news@shop.example.com"));
        // Two people, or a name in the place of an address, cannot be allowed together.
        assert_eq!(from("a@example.com, news@shop.example.com"), None);
        assert_eq!(from("\"news@shop.example.com\" <nobody>"), None);

        let image = "http://cdn.example.com/a.png";
        let sources = |names: &[&str]| names.iter().map(ToString::to_string).collect();
        for (names, expected) in [
            (&["news@shop.example.com"][..], true),
            (&["cdn.example.com"], true),
            (&[], false),
            // Neither the rest of a name nor the website of the sender is enough.
            (
                &["example.com", "shop.example.com", "x@shop.example.com"],
                false,
            ),
        ] {
            let allowed = allowed(&sources(names), news.as_deref(), image);
            assert_eq!(allowed, expected, "{names:?}");
        }
        assert!(!allowed(&sources(&["news@shop.example.com"]), None, image));
    }
}
