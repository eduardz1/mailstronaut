# The interface

Mailstronaut is for daily mail. It should be quick to scan, say what is wrong when something is, and
have no control that no part of email needs.

## Use what GPUI Kit has

Before drawing something, look through the [catalogue of GPUI Kit](https://gpui-kit.com/component/).
A component brings its layout, colours, keyboard handling and disabled state with it. Do not wrap it in
one of our own, and do not rebuild one to match a picture. Replacing a component needs a limitation
that can be shown. Import everything through `gpui_kit`.

| Part | Components |
| --- | --- |
| Window | `Root`, `h_resizable` and `Sidebar` with Settings and the light/dark button at its foot. Each pane has a `TitleBar` of its own with what belongs to it: Compose and refresh over the folders, the search over the list, the commands of the message over the message. Only the last one has the buttons of the window. `StatusBar` appears while there is something to say. Below 1120 px the sidebar becomes a `Sheet`; below 900 px the list and the message take turns. |
| List of mail | `List` with a `ListDelegate`, sections for "Needs attention", dates, "Matches" and "Related"; `Avatar`, `Tag`, `Label`. |
| Message | Blitz draws it ([RENDERING.md](RENDERING.md)). Each lies on an outlined `GroupBox`. `Toolbar`, `Separator`, `DropdownMenu`, `Attachment`, `DescriptionList`; `Textarea` for "View as plain text". |
| Search filters | `Popover` with a `Form` of `Input` and `DatePicker`. |
| Writing | `Select` for the sender, `Input` with a list for recipients, `Textarea` with decorations for bold, italic and links. Kit has no rich text field, so `mailstronaut-mail/src/rich.rs` keeps the marks beside the text. |
| Settings | `Settings` with its pages, fields and outlined groups; `Form`, `Combobox`, `TimeField`, `NumberInput`, `Switch`. They take the place of the folders. Save and Discard stay outside the pages, so that a search cannot hide them. |
| Reminders | `DropdownMenu` for the ready times, `DatePicker` with a time for others. Chrono decides what the time means, not the component. |
| What went wrong | `Alert` while it lasts, `Notification` for what is over, `Empty` for nothing to show, `AlertDialog` before something that cannot be undone. |

## Rules

- **Selecting is not opening.** Arrows, a list that is loaded again and a view that comes back change
  nothing. A click or Enter opens a message, and only then can it be marked as read.
- **Routine work is silent.** Only what the user asked for shows a spinner, and a long first download
  one line with a real total.
- **Mail stays readable** while something fails, and the failure says what to do next, on the page
  where it can be done.
- **The deadline is visible** in the row and in the message, and can be corrected.
- **Plain words.** No names of protocols, files or components where a person reads them, except where
  they have to type them.
- **Everything has a name for a screen reader.** An icon needs `accessibility_label`, a field
  `aria_label`. Labels made by one line of code under the same parent have the same identity: give the
  row or the label an `.id(…)`, or a debug build stops and a release build leaves one of them out.
- **Both themes.** Take colours from the theme, never as numbers. `look.rs` gives the theme its
  surfaces, text, accent and corners, and is the only place with colours written out.
- **Three weights of text.** What is read first (sender, subject) is dark, what goes with it is
  `muted_foreground`, and only something unread or a heading is bold.
- **One main button in a view.** It is blue; the others are outlined or bare.
- **Lines of text stay short.** The message, a page of settings and the reminders have a greatest
  width, however wide the window is.
- **What concerns the open message** (a deadline, pictures left out, a translation) is one line above
  its text, made by `notice` in `workspace/reader.rs`, with its commands at the right.
- **A picture beside an attachment** may only come from its own checked bytes, never from an address in
  a mail. GPUI would load that, as the rules of the renderer do not hold there.

## Where the components need care

- `Link` with an address and `PopupMenuItem::link` open it at once with the default of the desktop. Mail
  uses a `Button` or a menu item that calls `link_portal.rs`, which checks the address first.
- A `Notification` of the system has no actions and cannot be taken back. Reminders and new mail use the
  portal directly (`mail_notify.rs`).
- A `List` with several rows selected does not report a click, so the row does. Escape clears the
  selection; the workspace catches it first and goes back to the open message.
- A `Combobox` which was filtered may only send `Confirm` and not `Change`: handle both.
- After a `DropdownMenu` closed, the focus has to be given back to its button by hand.
- The builder of a dialog runs again whenever it is drawn. Keep the state of its fields outside.

## Looking at it

After each change that can be seen, look at the running application with made-up mail in a private
session, in both themes, and show a picture of it. `bash checks/run.sh daily/session` starts one that
`checks/daily/drive.sh` controls. [DELIVERY.md](DELIVERY.md#checks-in-a-window) has the checks which
use the application as a person does.

Ask of every view: is it clear where I am, what is unread and what is open? Can I do my mail without the
mouse? What does it look like empty, loading, offline and with a very long name?
