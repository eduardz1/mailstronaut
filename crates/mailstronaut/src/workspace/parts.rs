//! The parts of the window that change by themselves.
//!
//! GPUI draws a whole view again when anything in it changes. Each of these is a view of its own,
//! and one in which nothing changed is taken from the last frame: scrolling a letter does not
//! draw the list and the folders. Whatever a part shows has to tell it of a change, by being a
//! view inside it or by being followed here. All but one follow the workspace.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, StyleRefinement, Styled as _,
    Subscription, WeakEntity, Window, base::cached_unless_a11y, div,
};

use super::{Layout, Workspace};

type Draw = fn(&mut Workspace, &mut Window, &mut Context<Workspace>) -> AnyElement;

pub(super) struct Part {
    workspace: WeakEntity<Workspace>,
    draw: Draw,
    _changes: Option<Subscription>,
}

impl Part {
    /// One that shows what stands still does not follow the workspace.
    fn new(draw: Draw, still: bool, cx: &mut Context<Workspace>) -> Entity<Self> {
        let workspace = cx.entity();
        cx.new(|cx| Self {
            workspace: workspace.downgrade(),
            draw,
            _changes: (!still).then(|| cx.observe(&workspace, |_, _, cx| cx.notify())),
        })
    }
}

impl Render for Part {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draw = self.draw;
        let drawn = self.workspace.update(cx, |this, cx| draw(this, window, cx));
        div()
            .id("part")
            .size_full()
            // What came under the pointer by being scrolled does not notice when it leaves.
            .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
            .children(drawn.ok())
    }
}

pub(super) struct Parts {
    folders: Entity<Part>,
    /// Apart from the rows, as one types in it.
    head: Entity<Part>,
    list: Entity<Part>,
    /// The rows that a message goes over when it is opened.
    before: Entity<Part>,
    message: Entity<Part>,
}

/// What the parts show of the composer, which is not in all of them.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Written {
    attention: usize,
    draft: bool,
    store: bool,
    answering: bool,
}

impl Parts {
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            folders: Part::new(Workspace::draw_folders, false, cx),
            head: Part::new(Workspace::draw_head, false, cx),
            list: Part::new(Workspace::draw_list, false, cx),
            before: Part::new(|this, _, cx| this.rows_before(cx), true, cx),
            message: Part::new(Workspace::draw_message, false, cx),
        }
    }
}

/// Fills its place, and is only drawn if it changed.
fn place(part: &Entity<Part>, window: &Window) -> AnyElement {
    let all = StyleRefinement::default().size_full();
    cached_unless_a11y(part.clone().into(), all, window)
}

impl Workspace {
    /// Follow what the parts show and have no view of.
    pub(super) fn follow_parts(&self, cx: &mut Context<Self>) -> [Subscription; 3] {
        let message = self.parts.message.clone();
        [
            cx.observe(&self.composer, |this, composer, cx| {
                let written = composer.read(cx);
                let written = Written {
                    attention: written.attention(),
                    draft: written.has_draft(),
                    store: written.has_store(),
                    answering: this.answering(cx),
                };
                if std::mem::replace(&mut this.written, written) != written {
                    cx.notify();
                }
            }),
            cx.observe(&self.reminders, |_, _, cx| cx.notify()),
            // It can also be waited for while it is not drawn.
            cx.observe(&self.html_reader, move |_, _, cx| {
                message.update(cx, |_, cx| cx.notify());
            }),
        ]
    }

    pub(super) fn folders_part(&self, window: &Window) -> AnyElement {
        place(&self.parts.folders, window)
    }

    /// The list with its head.
    pub(super) fn list_parts(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let head = div().flex_none().w_full().h(Layout::of(window).head());
        let rows = div().flex_1().w_full().min_h_0();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(crate::look::page(cx))
            .child(head.child(place(&self.parts.head, window)))
            .child(rows.child(place(&self.parts.list, window)))
    }

    /// Other rows stand behind the next message that comes.
    pub(super) fn renew_before(&self, cx: &mut Context<Self>) {
        self.parts.before.update(cx, |_, cx| cx.notify());
    }

    pub(super) fn before_part(&self, window: &Window) -> AnyElement {
        place(&self.parts.before, window)
    }

    pub(super) fn message_part(&self, window: &Window) -> AnyElement {
        place(&self.parts.message, window)
    }

    fn draw_folders(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        #[cfg(test)]
        crate::counts::add(crate::counts::Count::Folders);
        self.folders_pane(Layout::of(window), window, cx)
            .into_any_element()
    }

    fn draw_head(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        #[cfg(test)]
        crate::counts::add(crate::counts::Count::Head);
        let layout = Layout::of(window);
        self.draw_seen(|this| this.list_head(layout, cx).into_any_element())
    }

    fn draw_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        #[cfg(test)]
        crate::counts::add(crate::counts::Count::List);
        self.stage_rows(window, cx);
        self.draw_seen(|this| this.message_list(window, cx).into_any_element())
    }

    fn draw_message(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        #[cfg(test)]
        crate::counts::add(crate::counts::Count::Message);
        let layout = Layout::of(window);
        self.draw_seen(|this| {
            let covering = this.covers_list(layout, cx);
            this.pane(layout, covering, window, cx)
        })
    }
}
