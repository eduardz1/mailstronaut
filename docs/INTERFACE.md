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
| Window | `Root`, `h_resizable` and `Sidebar` with Settings and the light/dark button at its foot. Each pane has a `TitleBar` of its own with what belongs to it: Compose and refresh over the folders, the search over the list, the commands of the message over the message. Only the last one has the buttons of the window. The application asks to draw them itself, or COSMIC puts a bar with nothing else in it above all of this. `StatusBar` appears while there is something to say. Where the names of the folders do not fit, the `Sidebar` is collapsed to its icons, with the first letters of each account and a `Badge` for unread mail (`workspace/rail.rs`), or is a `Sheet`. |
| List of mail | `List` with a `ListDelegate`, sections for "Needs attention", dates, "Matches" and "Related"; `Avatar`, `Tag`, `Label`. |
| Message | Blitz draws it ([RENDERING.md](RENDERING.md)). They lie on outlined `GroupBox`es as on sheets of paper. `Toolbar`, `Separator`, `DropdownMenu`, `Attachment`, `DescriptionList`; `Textarea` for "View as plain text". |
| All mail of a place | `DropdownMenu` beside the search: only unread mail, choose all, mark all as read. The last asks in an `AlertDialog`, with the number. |
| Search filters | `Popover` with a `Form` of `Input` and `DatePicker`. |
| Writing | A bar on top with Send, the marks and what became of the draft. `Select` for the sender, `Input` with a list for recipients, `Textarea` with decorations for bold, italic and links. Kit has no rich text field, so `mailstronaut-mail/src/rich.rs` keeps the marks beside the text. |
| Settings | `Settings` with its pages, fields and outlined groups; `Form`, `Combobox`, `TimeField`, `NumberInput`, `Switch`. They take the place of the folders. Save and Discard stay outside the pages, so that a search cannot hide them. |
| Shortcuts | A page of `Settings` with a `DataTable`, `Kbd` and a `Dialog`. Kit has no field that takes keys, so `keymap/record.rs` is one. |
| Reminders | `DropdownMenu` for the ready times, `DatePicker` with a time for others. Chrono decides what the time means, not the component. |
| What went wrong | `Alert` while it lasts, `Notification` for what is over, `Empty` for nothing to show, `AlertDialog` before something that cannot be undone. |

## The shape of the window

`Layout` in `workspace/panes.rs` decides from the width and the height what stands where, and is the
only place which does. Its idea is that a window is divided across its longer side: what one opens
goes where there is room to spare, and nothing stands on top of a letter where height is scarce.

| What | Where |
| --- | --- |
| Folders | With their names, if the list and a letter fit beside them; as icons from 800 px; else in a menu. |
| No message open | The list has all the room. There is no empty pane. |
| An open message | Beside the list, if a letter keeps its 620 px; else below it in a window at least 900 px high; else over it, with buttons for the conversation before and after. Alt+Up and Alt+Down do the same everywhere. |
| Its sender, deadline, files and conversation | In a column beside the letter, if that keeps 760 px, or 620 px in a pane lower than 700 px; else on top of it. The column has what a letter of 900 px leaves, from 264 to 360 px. The subject runs over both columns where there is height enough. |
| An answer | Takes the place of that column, of which the sender, the subject and the date stay as a line over both. The deadline is over the letter and the conversation below it. Or it stands below the message, which then covers a list above it. |
| A row of the list | One line with the headings beside the rows from 840 px, if no message is beside the list; one line without the beginning of the text in a window lower than 700 px; else two lines. |

- The bars are lower in a window lower than 700 px, and when mail was last looked for is only in the
  tooltip of the refresh button.
- Much mail is made 600 px wide, so no letter gets less room than that unless the window is narrower.
- One can always see where one is: the menu button has the name of the place and its unread mail, with
  the account before the name of a folder; the icon of an account is marked for each of its folders.
- The search says where it looks, before one types and when it finds nothing.
- What a search found is counted beside the search and not in a line of its own.
- The open row, or else the first one in sight, stays where it is when the rows change their height.
- A list that was scrolled only because an open message took its room goes back to what it showed once
  there is room again (`mailbox/home.rs`), unless it was scrolled by hand meanwhile.
- Where the subject has little room, the tag of a deadline is one word or a date and the senders are
  narrower.

## Rules

- **Selecting is not opening.** The arrow keys go past mail, and where they are looks like what the pointer is on.
  While another message is open that row has a ring as well, because Delete and its like are for it.
  Only the open message has the strong colour and the light. The pointer is not seen while keys are used, and
  with Alt the same keys open what they come to. Arrows, a list that is loaded again and a view that comes back change
  nothing. A click or Enter opens a message, and only then can it be marked as read.
- **Routine work is silent.** Only what the user asked for shows a spinner, and a long first download
  one line with a real total.
- **Long work is asked for.** What keeps the processor busy for more than some minutes begins only when the user
  has said yes, knowing how long it takes. It then shows how far it is, and stops at once when it is told to.
- **Mail stays readable** while something fails, and the failure says what to do next, on the page
  where it can be done.
- **The deadline is visible** in the row and in the message, and can be corrected.
- **Plain words.** No names of protocols, files or components where a person reads them, except where
  they have to type them.
- **Everything has a name for a screen reader.** An icon needs `accessibility_label`, a field
  `aria_label`. Labels made by one line of code under the same parent have the same identity: give the
  row or the label an `.id(…)`, or a debug build stops and a release build leaves one of them out.
- **A tooltip names the keys** with `keymap::hint`, as they can be changed. No text has them written out.
- **Both themes.** Take colours from the theme, never as numbers. `look.rs` gives the theme its
  surfaces, text, accent and corners, and is the only place with colours written out. They are those of
  Kanagawa: Dragon in the dark, and the inks of Lotus on white in the light, where a yellow paper would
  fill most of the window. A `Look` has the few colours to choose, and all others are mixed from them.
  Theme files (`look/themes.rs`) go over that, so a colour in a view has to come from there as well.
- **Three weights of text.** What is read first (sender, subject) is dark, what goes with it is
  `muted_foreground`, and only something unread or a heading is bold.
- **One main button in a view.** It is blue; the others are outlined or bare. While something is
  written, it is Send, and Compose is outlined.
- **Lines of text stay short.** The message, a page of settings and the reminders have a greatest
  width, however wide the window is.
- **What concerns the open message** (a deadline, images left out, a translation) is one line above
  its text, made by `notice` in `workspace/reader.rs`, with its commands at the right. In the column
  beside a letter they are below the words.
- **Rules are made from mail** (`rules/editor.rs`). The dialog names what a message has in common with others and
  how many there are, and the conditions are only shown to whoever wants others. It says what it will do
  with real subjects before anything is saved. What it moves can be taken back for a moment. After one conversation was moved by hand, the notice
  offers to do this always.
- **Message details** only open to what is not there already: addresses behind names, copies, another
  address for answers, a late arrival. A letter without any of it has no arrow for them.
- **A picture beside an attachment** may only come from its own checked bytes, never from an address in
  a mail. GPUI would load that, as the rules of the renderer do not hold there.

## Light, colour and motion

The window is a quiet piece of space. Light falls into it from above, and what moves shows what became
of what.

- **Light.** `look::sky` lies behind the folders, the bars and the sheets of the open message, never
  behind the list. The main button glows, and the row of the open message has a light of its own that goes
  with it to the next.
- **Glass** (`look/glass.rs`). Where the user wants it and the compositor can blur what is behind a
  window, `look::sky` and `look::page` let it through, as much as `theme.opacity` says: the protocols
  for blurring have no word for it. A window that fills the screen has only other windows behind it
  and is opaque, unless `theme.opaqueWhenMaximized` is false. Each place has only one of the two behind it, as two layers would
  let less through. Letters, what one writes, menus and
  dialogs stay opaque, with `theme.background` or `theme.popover`.
- **A colour for each account** (`look::account`) stands beside its name, in the folders and in the rows. The
  letters or the name say the same without it. A row in one line beside a message has only the dot, with the
  name as its tooltip.
- **Initials** (`faces.rs`) lie on the row like a button: strongly coloured, lit from above and with a
  shadow, and in the list a gap around them, so that they stand out from a chosen row too. A picture is shown as it is.
- **A deadline** (`countdown.rs`) has a ring that closes over its last two weeks, and goes from amber to
  red with its tag. The line above the letter stays grey. The ring is not in the accessibility tree, as
  the words beside it say the same.
- **Empty places** show a drawing from `assets/scenes`, which take their colours from `look::scene`. The
  drawings have no words in them. They are made in the background, as that takes longer than a frame.
- **A place that is fetched for the first time** shows the rocket until its first page of mail or all of it is there, and
  then the list at once. The rocket hovers and stars go by for as long as it takes, as the only thing that moves
  without an end (`Waiting` in `scene.rs`). The astronaut stands still: there is nothing to wait for.
- **Motion** (`motion.rs`) ends within 250 ms, or 420 ms for a letter that was sent, is fast at first and never makes anyone wait. Only opacity,
  colour and an offset change. What moves is a picture above parts that have their new places already
  and take the pointer and the keys.
- **Rows** (`mailbox/glide.rs`) go on from place and speed when the list changes on the way. Kit's `List`
  cuts off each row at the edges of its place, so `mailbox/stage.rs` draws the moving ones over it.
- **Rows with more lines than before** show only as much of themselves as there is room for yet.
- **From one message to the next** nothing is half of each. `workspace/open.rs` has all that is known of
  the open message in one value, so the one before can be drawn as it was until the page of the next is
  there, for 250 ms at most. The same value is what is seen of a message on its way out.
- **From one message of a conversation to another** (`workspace/unfold.rs`) the line that was chosen
  grows into the sheet of its message, and the sheet that was open shrinks to a line. Where the
  conversation is a list beside the letter, the mark of the open message goes to its new place in it.
- **An open message** (`workspace/entrance.rs`) is a sheet that slides over the list and off it again. Its
  width is not animated: Blitz would have to lay out the page for every step. Messages opened quickly
  one after another are there at once.
  Until the page of a first message is made, for half a second at most, an empty sheet and the
  buttons below it are not seen, as they would jump when it comes.
- **A window that takes another shape** (`workspace/shift.rs`), as when another program opens beside it,
  has its new layout at once, and each pane is drawn on its way there from the part of the window that
  it had. COSMIC stretches the picture of a window from its old place to the new one, so the first new
  picture has to be divided as the last was. What is inside a pane is not laid out again on the way: the
  pane is cut off where it ends for now. A pane that goes is seen until others have covered it. While a
  window is resized by hand, only panes that get another place do this.
  They go to their places in the same way when an answer takes the room of the list or gives it back.
- **A message that was sent** (`composer/leaving.rs`) folds down into the notice "Sent to …", with its
  words fading on it. The mailbox is there at once and can be used. Kit slides a notice in from below,
  so this one is not seen until the letter lies on its place.
- **At rest no frame is drawn.** Whatever moves asks for frames only until it ends, and the rocket only while it
  waits.
- **Only what changed is drawn again** (`workspace/parts.rs`): at 240 Hz a frame has 4 ms. The folders, the
  head of the list, its rows and the open message are views of their own, and GPUI takes one that nobody
  notified from the last frame. So whatever a part shows has to tell it of a change: the workspace does, a
  view inside it does, and for the rest there is `follow_parts`. They stand beside each other and never in
  each other, as GPUI draws everything inside a view that it draws. While a screen reader listens, all of
  the window is drawn each time, because GPUI leaves the names in a part it reuses out of the tree;
  `checks/mailbox/parts.py` compares the two pictures.
- **Reduced motion** is a setting of the desktop, which Kit reads, unless `animations` says on or off.
  What has a clock of its own, as the rows, the panes and the open message, asks `cx.reduce_motion()` by
  itself. `checks/settings/motion.py` looks at the pictures between two views.

## Where the components need care

- `Link` with an address and `PopupMenuItem::link` open it at once with the default of the desktop. Mail
  uses a `Button` or a menu item that calls `link_portal.rs`, which checks the address first.
- A `Notification` of the system has no actions and cannot be taken back. Reminders and new mail use the
  portal directly (`mail_notify.rs`).
- A `List` with several rows selected does not report a click, so the row does. Escape clears the
  selection; the workspace catches it first and goes back to the open message.
- A `Textarea` forgets the column that Down and Up go back to when a selection is set from outside, and
  draws selections only while it has the focus, or the part named in `set_selection_focus` has it.
- A `Textarea` has no way to hide its own thin cursor, so it is seen beside the block cursors of Vim and
  Helix. It also makes one of several selections that touch; `mailstronaut-modal` remembers them.
- `NoAction` for a key only hides what is bound to it; the key then still goes to `on_key_down`.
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
