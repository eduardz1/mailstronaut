"""Spam goes to Junk and comes back from there, and a backlog of any size is cleared in a few steps."""

import time

from between import Line, Other, many
from ui import BUTTON, ITEM, PLACE, ROW, App, key, mail, query, say, unread, wait

line = Line()
other = Other(line)
inbox = mail / "work"
many(inbox, "Prize", 5)
many(inbox, "Bulletin", 700)


def places(subject):
    """Where the server has these messages."""
    return {name: found for name in ["INBOX", "Junk", "Archive"] if (found := len(other.find(name, subject)))}


def all_here(app, what):
    app.click("List actions", BUTTON)
    app.click(what, ITEM)


with App() as app:
    app.arrived()
    wait("all of it", lambda: query("SELECT count(*) FROM messages WHERE subject LIKE 'Bulletin %'")[0][0] == 700, 60)

    app.search("Prize")
    app.open("Prize 0000", "Hello.")
    app.click("Move to Junk", BUTTON)
    app.find("Moved to Junk")
    app.rows()
    app.all("Prize", ROW)[0].click()
    key("shift", "Down")
    key("shift", "Down")
    app.find("3 selected")
    app.picture("choice")
    app.click("Move to Junk", BUTTON)
    wait("four of them in Junk", lambda: places("Prize") == {"INBOX": 1, "Junk": 4}, 20)
    say("one and several are taken for spam")

    app.click("Junk", PLACE)
    wait("them in the list", lambda: len(app.all("Prize", ROW)) == 4)
    app.picture("junk")
    app.open("Prize 0000", "Hello.")
    key("alt", "j")
    app.find("Moved to Inbox")
    wait("it in the inbox", lambda: places("Prize") == {"INBOX": 2, "Junk": 3}, 20)
    say("what is not spam comes back")

    key("ctrl", "1")
    waiting = len(unread())
    all_here(app, "Unread only")
    app.find("Show read mail too")
    app.rows()
    app.picture("unread")
    app.open("Bulletin 0014", "Hello.")
    app.find("Mark unread")
    time.sleep(1)
    assert app.all("Bulletin 0014", ROW), "a message leaves the list while it is read"
    app.picture("unread-open")
    app.click("Bulletin 0012", ROW)
    app.gone("Bulletin 0014", ROW)
    key("Escape")
    key("Escape")
    app.gone("Show read mail too")
    say("read mail can be left out")

    app.gone("Mark unread")
    key("alt", "Down")
    app.find("Mark unread")
    key("Escape")
    say("with nothing open, the keys begin where the list is")

    app.click("work", PLACE)
    app.search("")
    key("ctrl", "l")
    began = time.monotonic()
    key("ctrl", "a")
    chosen = app.find("selected").name
    print(chosen, f"in {time.monotonic() - began:.1f} s")
    assert int(chosen.split()[0]) > 700, chosen
    began = time.monotonic()
    key("alt", "e")
    app.find("conversations moved to Archive", seconds=30)
    print(f"archived in {time.monotonic() - began:.1f} s")
    app.click("Undo", BUTTON)
    app.gone("moved to Archive")
    wait("all of it again", lambda: query("SELECT count(*) FROM pending_moves")[0][0] == 0, 30)
    assert places("Bulletin") == {"INBOX": 700}
    say("all is chosen at once, moved and taken back")

    key("ctrl", "1")
    app.picture("before")
    all_here(app, "Mark all as read…")
    app.find("messages as read?")
    time.sleep(0.5)
    app.picture("question")
    app.click("Mark as read", BUTTON)
    wait("nothing unread in the inboxes", lambda: not any("Bulletin" in subject for subject in unread()))
    wait("the server to know", lambda: not other.ask(other.select, "INBOX") or not other.ask(other.uid, "SEARCH", "UNSEEN")[0].split(), 30)
    assert waiting > 700 and any("Prize" in subject for subject in unread()), "Junk was not asked about"
    app.picture("read")
    say("a whole place is read")
