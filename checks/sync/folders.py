"""Mail that a server sorts into folders of one's own is there without opening them, costs nothing
while nothing happens in them, and shows one quiet picture while it is fetched for the first time."""

import hashlib
import time

from between import Line, many
from ui import BUTTON, PLACE, ROW, App, deliver, folder, key, mail, run, say, wait

line = Line()
inbox = mail / "work"
many(inbox / ".Lists", "Digest", 400)
many(inbox / ".Projects", "Project note", 3)
many(inbox / ".Empty", "Nothing", 0)

# The server takes its time with the longest folder.
line.says = lambda answer, chosen: time.sleep(0.02) or answer if chosen == "Lists" and b" FETCH " in answer else answer


def moving(app):
    """Whether the picture in the middle of the list is another one after a moment."""
    left, top, width, _ = app.find("Getting your mail…").box
    place = f"{left + width // 2 - 150},{top - 240} 300x230"
    shots = []
    for _ in range(2):
        run("grim", "-g", place, folder / "waiting.png")
        shots.append(hashlib.sha256((folder / "waiting.png").read_bytes()).digest())
        time.sleep(0.4)
    return shots[0] != shots[1]


line.online = False
with App() as app:
    app.click("work", PLACE)
    app.find("Not downloaded yet")
    app.picture("unreachable")
    line.online = True
    app.click("Check for mail", BUTTON)
    app.gone("Not downloaded yet")
    say("mail that could not be fetched yet is not said to be none")

    app.click("Toggle work submenu")
    app.click("Lists", PLACE)
    looks, rows = 0, []
    time.sleep(0.5)
    app.picture("opened")
    app.find("Getting your mail…")
    assert moving(app), "the picture stands still"
    app.picture("waiting")
    while not rows:
        names = [node.name for node in app.nodes()]
        rows = [node.name for node in app.all("Digest", ROW)]
        assert rows or "Getting your mail…" in names, "something else is shown meanwhile"
        looks += 1
    assert looks > 1 and len(rows) > 5, (looks, rows)
    say("one picture is shown until there is a list")
    line.says = lambda answer, chosen: answer
    app.click("Empty", PLACE)
    app.find("No mail here")

    key("ctrl", "1")
    app.arrived()
    app.find("Projects · 3 unread", PLACE, 30)
    app.find("Lists · 400 unread", PLACE, 30)
    say("folders are fetched without opening them")

    chosen = set()

    def note(answer, name):
        chosen.add(name)
        return answer

    # What is left of the first round.
    time.sleep(3)
    line.says = note
    key("ctrl", "r")
    wait("a round", lambda: "INBOX" in chosen)
    time.sleep(3)
    assert chosen <= {"", "INBOX"}, chosen
    say("nothing is asked of folders in which nothing happened")

    deliver("work/.Projects", "Kim <kim@example.test>", "Sorted by the server", "Hi.")
    key("ctrl", "r")
    app.find("Projects · 4 unread", PLACE, 20)
    assert "Projects" in chosen and "Lists" not in chosen, chosen
    app.search("Sorted by the server")
    app.click("work", PLACE)
    app.find("Sorted by the server", ROW)
    say("new mail in them is counted and found")
