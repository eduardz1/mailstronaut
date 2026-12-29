//! What Kit's sidebar has no part for: accounts and numbers where names do not fit.

use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, Collapsible, Icon,
    badge::Badge,
    sidebar::{SidebarItem, SidebarMenu, SidebarMenuItem},
};
use gpui::{
    App, ElementId, Hsla, IntoElement, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

/// A menu. In the narrow sidebar each has one item, over which its number lies, and a sign in the
/// place of its picture. Kit's pictures are drawings and never letters.
#[derive(Clone)]
pub(super) struct Entry {
    menu: SidebarMenu,
    count: usize,
    /// The number is not of something new.
    calm: bool,
    sign: Option<(String, Hsla)>,
}

impl Entry {
    pub(super) const fn menu(menu: SidebarMenu) -> Self {
        Self {
            menu,
            count: 0,
            calm: false,
            sign: None,
        }
    }

    pub(super) fn counted(item: SidebarMenuItem, count: usize) -> Self {
        Self {
            count,
            ..Self::menu(SidebarMenu::new().child(item))
        }
    }

    pub(super) fn calm(self) -> Self {
        Self { calm: true, ..self }
    }

    pub(super) fn account(item: SidebarMenuItem, sign: String, colour: Hsla) -> Self {
        // The empty picture keeps the room, and the name as a tooltip.
        Self {
            sign: Some((sign, colour)),
            ..Self::counted(item.icon(Icon::default()), 0)
        }
    }
}

impl Collapsible for Entry {
    fn collapsed(mut self, collapsed: bool) -> Self {
        self.menu = self.menu.collapsed(collapsed);
        self
    }

    fn is_collapsed(&self) -> bool {
        self.menu.is_collapsed()
    }
}

impl SidebarItem for Entry {
    fn render(
        self,
        id: impl Into<ElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let (letters, count) = (
            cx.theme().foreground,
            if self.calm {
                cx.theme().muted_foreground
            } else {
                cx.theme().primary
            },
        );
        let sign = self.sign.map(|(sign, colour)| {
            div()
                .size(px(22.))
                .rounded_full()
                .border_1()
                .border_color(colour)
                .bg(colour.opacity(0.16))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .font_semibold()
                .text_color(letters)
                .child(sign)
        });
        // Kit's badge moves out by this for each digit, and beside the rail it would be cut off.
        let digits = match self.count {
            0 => 0,
            count => count.to_string().len().min(3),
        };
        let inwards = px(3.) * digits;
        let over = Badge::new()
            .count(self.count)
            .color(count)
            // Wider than the picture, so that the number covers only its corner.
            .child(
                div()
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(sign),
            );
        let place = div().absolute().inset_0().flex();
        div()
            .relative()
            // Kit puts none between the parts of a group, and the backgrounds would touch.
            .when(self.menu.is_collapsed(), |entry| entry.mb(px(6.)))
            .child(self.menu.render(id, window, cx))
            .child(
                place
                    .left(-inwards)
                    .right(inwards)
                    .items_center()
                    .justify_center()
                    .child(over),
            )
    }
}

/// The first letter of each name, or as much as tells them apart: two letters, or else a number.
pub(super) fn signs(names: &[String]) -> Vec<String> {
    let begin = |name: &String, letters| -> String {
        let mut letters = name.chars().filter(|c| c.is_alphanumeric()).take(letters);
        let first = letters.next().map(char::to_uppercase);
        first.into_iter().flatten().chain(letters).collect()
    };
    names
        .iter()
        .enumerate()
        .map(|(place, name)| {
            (1..=2)
                .map(|letters| (letters, begin(name, letters)))
                .find(|(letters, sign)| {
                    let same = names.iter().filter(|other| begin(other, *letters) == *sign);
                    !sign.is_empty() && same.count() == 1
                })
                .map_or_else(|| (place + 1).to_string(), |(_, sign)| sign)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn accounts_can_be_told_apart_by_their_letters() {
        let signs = |names: &[&str]| {
            let names: Vec<_> = names.iter().map(|name| (*name).to_owned()).collect();
            super::signs(&names)
        };
        assert_eq!(signs(&["work", "home"]), ["W", "H"]);
        assert_eq!(signs(&["work", "website", "home"]), ["Wo", "We", "H"]);
        assert_eq!(signs(&["work", "work", "élan"]), ["1", "2", "É"]);
        assert_eq!(signs(&["", "(home)"]), ["1", "H"]);
    }
}
