"""Small windows: a message covers the list, and the mouse and the keys mean that message."""

import time

from ui import ROW, App, key, query, run, say, wait, write


def size(mode):
    run("swaymsg", "output", "HEADLESS-1", "mode", mode)
    time.sleep(0.5)


def press(across, down):
    """A click in one command, as there is little time while something moves."""
    run("swaymsg", f"seat seat0 cursor set {across} {down}; seat seat0 cursor press button1; seat seat0 cursor release button1")


def subject(row):
    return row.name.split(" · ")[1]


def folder_of(words):
    rows = query("SELECT f.name FROM messages m JOIN effective_memberships s ON s.message_id=m.id JOIN folders f ON f.id=s.folder_id WHERE m.subject=?", words)
    return {name for (name,) in rows}


with App() as app:
    app.arrived()
    # A message found to be urgent goes to the top, away from where a click is meant for it.
    wait("all mail to be judged", lambda: not query(
        "SELECT 1 FROM effective_memberships s JOIN folders f ON f.id=s.folder_id LEFT JOIN analysis a ON a.message_id=s.message_id "
        "WHERE f.name='INBOX' AND a.message_id IS NULL"), 30)
    size("948x572")
    app.rows()
    first, second, third = [row for row in app.all(role=ROW) if row.name][1:4]
    heading = lambda row: wait(f"{subject(row)!r} alone", lambda: app.has(subject(row)) and not app.has("", ROW))

    # What is clicked while the message slides over the list is the message, and no row under it.
    left, top, width, height = first.box
    under = third.box[1] + third.box[3] // 2
    for _ in range(2):
        press(left + 200, top + height // 2)
        # Under way, or there already: a click before that would rightly be one on the list.
        app.find("Back to the list")
        press(left + width - 30, under)
        time.sleep(0.5)
        heading(first)
        key("Escape")
        app.gone("Back to the list")
        app.rows()
    say("a click on a message that is still arriving does not reach the list")

    press(left + 200, top + height // 2)
    heading(first)
    key("alt", "Down")
    heading(second)
    key("alt", "Down")
    heading(third)
    key("alt", "Up")
    heading(second)
    say("the keys lead to the next conversation and back without the list")

    assert folder_of(subject(second)) == {"INBOX"}
    key("Delete")
    wait("the message to leave the inbox", lambda: "INBOX" not in folder_of(subject(second)))
    heading(third)
    say("Delete means the message that covers the list")

    # A third of the screen: the places are behind one button, which says how much is unread.
    if app.has("Back to the list"):
        key("Escape")
    size("629x1152")
    app.click("Inbox. Show mailboxes")
    for place in ("Reminders", "Drafts"):
        app.find(place)
    key("Escape")
    say("a narrow window keeps the places behind a button")

    # Another program opens beside this one: everything goes to its new place and can be used there.
    tiles = ("1904x1152", "948x1152", "948x572", "1904x378", "629x1152", "1904x572", "948x1152")

    def through(quickly, shows):
        for mode in tiles:
            run("swaymsg", "output", "HEADLESS-1", "mode", mode)
            time.sleep(0.12 if quickly else 0.6)
            if not quickly:
                shows()

    # An open message far down takes the room of what needs attention only as long as it has to.
    def seen():
        return [(row.name, row.box) for row in app.all(role=ROW) if row.name]

    def as_before(rows):
        wait("the list as it was before", lambda: seen() == rows)

    size("1904x1152")
    app.rows()
    alone = seen()
    # One that was read already, so that the list is the same afterwards.
    app.click(next(name for name, _ in alone[10:] if " · read · " in name).split(" · ")[1], ROW)
    app.find("Back to the list")
    time.sleep(0.5)
    beside = seen()
    for mode in ("948x1152", "948x572", "948x1152"):
        size(mode)
        app.find("Back to the list")
    assert seen()[0][0] != beside[0][0], "the open row is not kept in sight"
    size("1904x1152")
    as_before(beside)
    size("948x1152")
    app.click("Back to the list")
    app.gone("Back to the list")
    wait("the beginning of the list", lambda: seen()[0][0] == alone[0][0])
    size("1904x1152")
    as_before(alone)
    say("a list that made way for a message goes back to what it showed")

    app.rows()
    through(True, None)
    app.rows()
    app.click(subject(first), ROW)
    app.find("Back to the list")
    through(True, None)
    through(False, lambda: app.find("Back to the list"))
    app.click("Reply")
    app.find("To recipients")
    write("Still here.")
    through(False, lambda: app.find("To recipients"))
    through(True, None)
    app.focus("Message body")
    write(" And here.")
    wait("both sentences", lambda: any("Still here. And here." in node.text for node in app.all("Message body")))
    say("a window that takes another shape keeps what is open, and where one writes")
