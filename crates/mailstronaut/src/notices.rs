//! Passing notices in the corner. On the page they would push the message away from the pointer.

use gpui::component::{
    WindowExt as _,
    notification::{Notification, NotificationType},
};
use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
};

/// An error as a person would write it: these come from several libraries' worth of habits.
pub fn sentence(error: &str) -> String {
    let mut letters = error.trim().trim_end_matches('.').chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).chain(['.']).collect()
}

/// What the reader is doing is told one notice at a time.
struct Latest;

/// A notice which a screen reader says too: the text Kit draws by itself has no name.
pub fn notice(
    kind: impl Into<Option<NotificationType>>,
    text: impl Into<SharedString>,
) -> Notification {
    let text = text.into();
    let notice = Notification::new().content(move |_, _, _| words(text.clone()));
    match kind.into() {
        Some(kind) => notice.with_type(kind),
        None => notice,
    }
}

pub fn words(text: SharedString) -> AnyElement {
    div()
        .id("notice")
        .role(Role::Alert)
        .aria_label(text.clone())
        .text_sm()
        .child(text)
        .into_any_element()
}

/// Say that something went well.
pub fn confirm(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    window.push_notification(notice(NotificationType::Success, text), cx);
}

/// Say that something failed.
pub fn complain(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    window.push_notification(notice(NotificationType::Error, text), cx);
}

/// Say what became of the last thing the reader did.
pub fn say(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    window.push_notification(notice(None, text).id::<Latest>(), cx);
}

/// Say what is going on, until [`say`] or [`quiet`].
pub fn progress(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    window.push_notification(notice(None, text).id::<Latest>().autohide(false), cx);
}

pub fn quiet(window: &mut Window, cx: &mut App) {
    window.remove_notification::<Latest>(cx);
}
