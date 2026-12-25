"""What one does is done to the message one means: an older one of a conversation, the one whose menu
is open while mail arrives, one that another device has marked, and one that is on its way elsewhere."""

import time

from between import Line, Other
from ui import BUTTON, ITEM, PLACE, ROW, App, deliver, key, pointer, query, run, say, unread, wait

other = Other(Line())
CLAIRE = "Réunion décalée"
SEMINAR = "Seminar tomorrow at 14:00, room 204"


def size(mode):
    run("swaymsg", "output", "HEADLESS-1", "mode", mode)
    time.sleep(0.8)


def folders(subject):
    return {name for (name,) in query("SELECT f.name FROM messages m JOIN effective_memberships s ON s.message_id=m.id JOIN folders f ON f.id=s.folder_id WHERE m.subject=?", subject)}


def marks():
    """Of the messages about the proposal, the oldest first: read and starred."""
    return query("SELECT s.seen, s.starred FROM messages m JOIN effective_memberships s ON s.message_id=m.id WHERE m.subject LIKE '%Observing proposal%' GROUP BY m.id ORDER BY m.received_at")


def changed(keys):
    before = marks()
    key(*keys)
    wait("a mark", lambda: marks() != before)
    return [place for place, pair in enumerate(zip(before, marks())) if pair[0] != pair[1]]


def menu(app, words):
    app.rows()
    app.all(words, ROW)[0].click("button3")
    return app.find("Archive", ITEM)


with App() as app:
    app.arrived()
    for mode in ["1904x1152", "948x1152", "948x572"]:
        size(mode)
        app.rows()
        app.click("Observing proposal", ROW)
        app.click("Noor", BUTTON)
        time.sleep(0.6)
        for letter in "su":
            starred = changed(["alt", letter])
            again = changed(["alt", letter])
            assert starred == again and len(starred) == 1 and starred != [len(marks()) - 1], (mode, letter, starred, again)
        key("Escape")
    say("the keys mark the older message that is open")

    size("1904x1152")
    left, top, width, height = menu(app, "Ufficio").box
    pointer("set", left + width // 2, top + height // 2)
    deliver("work", "New <new@example.test>", "Just arrived", "Hello.")
    app.find("Just arrived", ROW, 25)
    app.rows()
    before = unread()
    pointer("press", "button1")
    pointer("release", "button1")
    wait("the message of the menu in the archive", lambda: "INBOX" not in folders("Iscrizione al corso di laurea"))
    assert unread() == before, before - unread()
    say("a menu stays with its row while mail arrives")

    app.open("Claire", "La réunion")
    menu(app, "Seminars")
    for letter in "edsu":
        key("alt", letter)
    time.sleep(0.8)
    assert "INBOX" in folders(CLAIRE) and "INBOX" in folders(SEMINAR), (folders(CLAIRE), folders(SEMINAR))
    assert app.has("Archive", ITEM)
    key("Escape")
    app.gone("Archive", ITEM)
    say("a key does nothing to the open message under the menu of another")

    app.click("Seminars", ROW)
    app.find("Mark unread", BUTTON)
    app.find("Unstar", BUTTON)
    for change, shown in [("-FLAGS (\\Flagged)", "Star"), ("+FLAGS (\\Flagged)", "Unstar"), ("-FLAGS (\\Seen)", "Mark read")]:
        for uid in other.find("INBOX", "Seminar tomorrow"):
            other.ask(other.uid, "STORE", uid, *change.split(" ", 1))
        app.find(shown, BUTTON, 25)
    key("alt", "s")
    wait("the star taken away", lambda: not query("SELECT 1 FROM messages m JOIN effective_memberships s ON s.message_id=m.id WHERE m.subject=? AND s.starred", SEMINAR))
    say("the buttons know what another device did")

    app.open("Claire", "La réunion")
    app.click("Remind", BUTTON)
    app.click("In one hour")
    app.find("Reminder set", BUTTON)
    key("Delete")
    app.gone("Claire", ROW)
    key("ctrl", "3")
    app.click("Open", BUTTON)
    app.page("La réunion")
    say("a reminder opens a message that is on its way to Trash")

    key("Escape")
    app.gone("Trash", BUTTON)
    app.click("All mail · Robin Reader · work")
    app.click("Trash", PLACE)
    app.find("Claire", ROW, 30)
    app.open("Claire", "La réunion")
    key("Delete")
    app.find("already in Trash")
    say("mail in Trash is not moved there again")
