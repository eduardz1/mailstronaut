"""A part of the window in which nothing changed is taken from the last frame. That is only done
while no screen reader listens, as in no other check. So everything is done here unheard, and must
look the same as with a reader, for which all of the window is drawn again."""

import os
import time
from pathlib import Path

from ui import BUTTON, ENTRY, ROW, App, key, pointer, run, say, screen, wait, write


def settled():
    """The screen once nothing moves in it. On a busy computer the next frame can be long in coming."""
    before = None
    while (now := screen()) != before:
        before = now
        time.sleep(1)
    return now


def unheard(what, act, *places):
    """Do something with nobody listening. `places` are found before."""
    pointer("set", 2, 2)
    app.listen(False)
    time.sleep(0.5)
    act(*places)
    time.sleep(0.5)
    pointer("set", 2, 2)
    width, _, reused = settled()
    app.picture("reused")
    app.listen(True)
    wait("the names of what is on the screen", lambda: len(app.nodes()) > 5)
    _, _, anew = settled()
    points = (at for at in range(0, len(anew), 3) if reused[at : at + 3] != anew[at : at + 3])
    other = [] if reused == anew else [(at // 3 % width, at // 3 // width) for at in points]
    # The minute can have changed in between.
    for left, top, wide, high in (node.box for node in app.all("Updated")):
        other = [(x, y) for x, y in other if not (left <= x < left + wide and top <= y < top + high)]
    # A text cursor may be there in one of them.
    if len(other) > 60:
        app.picture("anew")
        raise AssertionError(f"{what}: {len(other)} points were not drawn again, the first at {other[0]}")
    say(what)


def click(box):
    pointer("set", box[0] + box[2] // 2, box[1] + box[3] // 2)
    pointer("press", "button1")
    pointer("release", "button1")


def opened(act, *places):
    """Open an unread message and wait until the server has it as read: the list shows that only then."""
    read = lambda: sum("S" in mail.name.partition(":2,")[2] for mail in Path(os.environ["mail_root"]).rglob("cur/*"))
    before = read()
    act(*places)
    wait("the message is read", lambda: read() > before, 20)


def box(name, role=None):
    return app.find(name, role).box


def turn(box, notches):
    pointer("set", box[0] + box[2] // 2, box[1] + 200)
    run("wlrctl", "pointer", "scroll", notches, 0)
    # The scroll bar goes by itself after two seconds.
    time.sleep(3)


with App() as app:
    app.arrived()
    row = box("The quiet return of small telescopes", ROW)
    unheard("the pointer over a row", lambda: pointer("set", row[0] + 300, row[1] + 10))
    unheard("the list scrolled", turn, row, 200)
    unheard("and back", turn, row, -400)
    unheard("a message opened", opened, click, box("The quiet return of small telescopes", ROW))
    page = box("The quiet return of small telescopes")
    unheard("its page scrolled", turn, page, 100)
    unheard("the next one", opened, lambda: key("alt", "Down"))
    unheard("marked as unread", lambda: key("alt", "u"))
    # And what it says of that is gone again.
    unheard("archived", lambda: [key("alt", "e"), time.sleep(9)])
    unheard("closed", lambda: key("Escape"))
    unheard("several rows chosen", lambda: [key("ctrl", "l"), key("shift", "Down"), key("shift", "Down")])
    unheard("the other colours", lambda: key("ctrl", "shift", "d"))
    unheard("another place", click, box("Drafts & outbox"))
    unheard("a message written", lambda: [key("ctrl", "n"), time.sleep(1), write("ada@example.test")])
    unheard("the inbox again", click, box("Inbox"))
    unheard("a search", lambda: [key("ctrl", "k"), write("telescopes"), time.sleep(4)])
    unheard("its filters", click, box("Search filters", BUTTON))
    entry = [node for node in app.all(role=ENTRY) if node.name != "Search mail"][0].box
    unheard("words in a filter", lambda: [click(entry), write("ada")])
