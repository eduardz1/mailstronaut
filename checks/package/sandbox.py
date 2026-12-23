"""What a sandbox asks of the desktop besides files: notifications, and leave to go on without a
window. Outside a sandbox nobody has to be asked for the second.

    APP=flatpak/in-sandbox.sh bash checks/run.sh package/sandbox
"""

import json
import os
import sqlite3
import time

from ui import BUTTON, App, Portal, config, database, deliver, query, run, say, unread, wait

portal = Portal()
config.write_text(config.read_text().replace("priority.enabled", "background.enabled = true; priority.enabled"))


def notes(word="add"):
    path = portal.folder / "notifications.jsonl"
    return [note for line in (path.read_text().splitlines() if path.exists() else []) if word in (note := json.loads(line))]


def click(note, action, *generation):
    (portal.folder / "notification-invoke").write_text(" ".join(map(str, (note["add"], action, *generation))))


def close():
    run("swaymsg", '[app_id="io.github.eduardz1.Mailstronaut"] kill')


with App() as app:
    app.arrived()
    run("swaymsg", "workspace", "2")
    time.sleep(1)
    deliver("work", "Ada Rossi <ada@example.test>", "While you were away", "The telescope is free tonight.")
    note = wait("a notification", notes, 20)[-1]
    assert note["title"].startswith("New mail"), note
    click(note, "open-inbox")
    # The test desktop does not bring a window forward by itself.
    time.sleep(1)
    run("swaymsg", "workspace", "1")
    wait("the message to be opened", lambda: app.has("The telescope is free tonight."), 20)
    wait("it to be read", lambda: "While you were away" not in unread())
    wait("the notification to go", lambda: notes("remove"))
    say("new mail is announced, and a click on it opens the message")

    app.open("Thesis committee form due soon", "Please send your thesis committee form")
    app.click("Remind", BUTTON)
    app.click("In one hour")
    wait("the reminder", lambda: query("SELECT 1 FROM reminders"))
    app.ended = True
    if os.environ["APP"].endswith("in-sandbox.sh"):
        (portal.folder / "background-answer").write_text("no")
        close()
        app.process.wait(timeout=20)
        assert "panicked" not in app.log.read_text()
        say("it ends with its window if the desktop does not want it to go on")

# An hour later.
with sqlite3.connect(database) as store:
    store.execute("UPDATE reminders SET due_at = ?", (int(time.time()) + 5,))
(portal.folder / "background-answer").write_text("yes")
with App() as app:
    reminder = lambda: [note for note in notes() if note["title"] == "Mail reminder"]
    note = wait("the reminder", reminder, 30)[-1]
    generation = query("SELECT generation FROM reminders")[0][0]
    close()
    time.sleep(2)
    assert app.process.poll() is None
    app.use_keyboard()
    time.sleep(0.5)
    click(note, "open", generation)
    app.page("Please send your thesis committee form")
    say("a reminder comes, and a click on it opens the window at its message")
    app.ended = True
