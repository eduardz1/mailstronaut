//! Taking keys down as they are pressed, before they do anything.

use std::time::{Duration, Instant};

use gpui::assets::IconName;
use gpui::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    kbd::Kbd,
};
use gpui::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, Keystroke, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};

/// Keys this soon after each other belong together, as `g` and `g` do.
const TOGETHER: Duration = Duration::from_secs(1);

/// A field that has the keys which are pressed in it.
pub struct Recorder {
    focus: FocusHandle,
    name: SharedString,
    pub keys: Vec<Keystroke>,
    last: Option<Instant>,
    _keys: Subscription,
}

/// The keys are other ones now.
pub struct Recorded;

impl EventEmitter<Recorded> for Recorder {}

impl Recorder {
    pub fn new(name: impl Into<SharedString>, window: &Window, cx: &mut gpui::App) -> Entity<Self> {
        let here = window.window_handle();
        cx.new(|cx: &mut Context<Self>| {
            let this = cx.entity().downgrade();
            let keys = cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle() != here {
                    return;
                }
                let taken = this.update(cx, |this, cx| {
                    this.focus.is_focused(window) && this.take(&event.keystroke, cx)
                });
                if taken.unwrap_or(false) {
                    cx.stop_propagation();
                }
            });
            Self {
                focus: cx.focus_handle().tab_stop(true),
                name: name.into(),
                keys: Vec::new(),
                last: None,
                _keys: keys,
            }
        })
    }

    /// Whether the key was taken down. Those which lead out of the field do that.
    fn take(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let bare = !key.modifiers.modified();
        if (bare || key.modifiers.shift) && key.key == "tab"
            || bare && ["escape", "enter"].contains(&key.key.as_str())
            || key.is_modifier_key()
        {
            return false;
        }
        let now = Instant::now();
        if self.last.is_none_or(|last| now - last > TOGETHER) {
            self.keys.clear();
        }
        self.last = Some(now);
        self.keys.push(Keystroke {
            key_char: None,
            ..key.clone()
        });
        cx.emit(Recorded);
        cx.notify();
        true
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keys.clear();
        window.focus(&self.focus, cx);
        cx.emit(Recorded);
        cx.notify();
    }

    /// The keys as the file has them.
    pub fn written(&self, cx: &gpui::App) -> String {
        let os = cx.platform_info().os;
        let keys = self.keys.iter().map(|key| key.unparse(os));
        keys.collect::<Vec<_>>().join(" ")
    }
}

impl Focusable for Recorder {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Recorder {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let hint = if focused {
            "Press the keys…"
        } else {
            "Click, then press the keys"
        };
        let keys: Vec<_> = self.keys.iter().map(Kbd::format).collect();
        let said = if keys.is_empty() {
            hint.to_owned()
        } else {
            keys.join(" ")
        };
        div()
            .id("recorder")
            .role(gpui::Role::TextInput)
            .aria_label(self.name.clone())
            .aria_value(said)
            .track_focus(&self.focus)
            .on_click(cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)))
            .h(px(32.))
            .px_3()
            .flex()
            .items_center()
            .gap_1()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(if focused {
                cx.theme().ring
            } else {
                cx.theme().input
            })
            .when(self.keys.is_empty(), |field| {
                field.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(hint),
                )
            })
            .children(self.keys.iter().cloned().map(Kbd::new))
            .when(!self.keys.is_empty(), |field| {
                field.child(div().flex_1()).child(
                    Button::new("clear-keys")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .accessibility_label("Clear the keys")
                        .tooltip("Clear")
                        .on_click(cx.listener(|this, _, window, cx| this.clear(window, cx))),
                )
            })
    }
}
