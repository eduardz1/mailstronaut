"""Every view with a screen reader on: names, the order of the keyboard, and the panes."""

import os
import pathlib
import subprocess
import time

from ui import BUTTON, ENTRY, NOTE, PAGE, ROW, App, deliver, key, pointer, run, say, wait, write

deliver("work", "Kim <kim@example.test>", "To several people", "All of them.", age=0.5, headers=[("Cc", "Ada Rossi <ada@example.test>, noor@example.test")])

with App() as app:
    app.arrived()
    row = wait("what the model says", lambda: next((name for name in app.rows() if "Doctoral Office" in name and "Needs" in name), None))
    assert "Thesis committee form due soon" in row and "unread" in row and "Needs attention" in row, row
    app.find("Dismiss priority for Thesis committee form due soon")

    # The keyboard goes through the list, and what it is on is named.
    key("ctrl", "l")
    key("Down")
    first = wait("a row with the keyboard", lambda: [name for name in app.focused() if " · " in name])
    key("Down")
    wait("the next row", lambda: [name for name in app.focused() if " · " in name] not in ([], first))
    say("rows say what they show, and the keyboard goes from one to the next")

    # What a message says, with everything around it.
    app.open("Thesis committee form due soon", "Please send your thesis committee form")
    assert "states a deadline" in app.find("Due ", NOTE).name
    for name in ("Save committee-form.pdf", "Open committee-form.pdf", "Archive", "Trash", "Star"):
        app.find(name)
    assert not app.has("Show details"), "everything is there already"
    key("ctrl", "shift", "t")
    app.focus("Message text")
    write("this cannot be written here")
    text = app.find("Message text").text
    assert "Please send your thesis committee form" in text and "cannot be written" not in text
    say("the text of a message is read out, and cannot be changed")

    # Every kind of message and every menu, looking for two parts with one identity.
    app.open("Invitation: Observing plan", "Let us go through the targets")
    for name in ("Room B204, second floor", "Accept", "Maybe", "Decline", "Open in calendar"):
        app.find(name)
    app.open("To several people", "All of them.")
    app.click("Show details", BUTTON)
    for name in ("Ada Rossi <ada@example.test>", "noor@example.test"):
        app.find(name)
    app.click("Hide details", BUTTON)
    app.gone("Ada Rossi <ada@example.test>")
    app.open("Lamp & Lens", "Everything for a longer night")
    app.find("Load images")
    app.open("Service des impôts", "Votre dossier est incomplet")
    app.open("Observing proposal", "This looks ready")
    app.click("2 more messages")
    for name, inside in (("Remind me", "Pick a time…"), ("More", "View as plain text"), ("Move to folder", "Search folders…"),
                         ("Correct deadline", "Save deadline"), ("Search filters", "Apply filters")):
        app.click(name, 43)
        app.find(inside)
        key("Escape")
        app.gone(inside)
    key("ctrl", "l")
    key("ctrl", "a")
    app.find(" selected")
    app.click("Clear the selection")
    say("messages, invitations and menus are named")

    key("ctrl", "n")
    app.focus("To recipients")
    write("draft@example.test")
    key("ctrl", "shift", "b")
    app.focus("Cc recipients")
    key("Tab")
    app.focus("Bcc recipients")
    key("ctrl", "shift", "b")
    app.gone("Cc recipients")
    app.focus("To recipients")
    key("Tab")
    app.focus("Subject")
    key("Tab")
    app.focus("Message body")
    app.click("Subject", ENTRY)
    for _ in range(12):
        key("shift", "Tab")
        if "Discard draft" in app.focused():
            break
    app.focus("Discard draft")
    key("Return")
    app.find("Discard", 43)
    app.picture("discard")
    key("Escape")
    app.focus("Discard draft")
    say("writing a message needs only the keyboard, and a dialog gives it back")

    app.click("Drafts & outbox")
    app.click("Reminders")
    app.click("Settings")
    app.click("work", 91)
    app.click("Incoming login")
    key("Tab")
    app.focus("Outgoing login")
    write("somebody")
    wait("what was written", lambda: app.find("Outgoing login", ENTRY).text.endswith("somebody"))
    app.click("Add account", 91)
    app.click("Account ID")
    key("Tab")
    app.focus("Your name")
    key("Tab")
    app.focus("Email address")
    key("ctrl", "shift", "e")
    app.find("Settings as Nix")
    key("Escape")
    say("settings are named and in order")

    # The panes are as wide as one makes them.
    app.click("Back to mail")
    app.rows()
    left, top, width, height = app.find("Doctoral Office", ROW).box
    pointer("set", left + width + 8, top + 40)
    pointer("press", "button1")
    # Only relative movement reaches the window while a button is held.
    for step in (5, 65):
        run("wlrctl", "pointer", "move", step, 0)
        time.sleep(0.1)
    pointer("release", "button1")
    wait("a wider list", lambda: app.find("Doctoral Office", ROW).box[2] >= width + 40)
    run("swaymsg", "output", "HEADLESS-1", "mode", "960x720")
    say("the list can be made wider")
    # The message has the place of the list here, so the list can be walked from it.
    page = app.find("", PAGE).name
    app.click("Next conversation", BUTTON)
    wait("the next message", lambda: page not in [node.name for node in app.all(role=PAGE)])
    app.click("Previous conversation", BUTTON)
    app.page(page)
    app.picture("narrow")
    say("the next message is reached without the list")

    run("swaymsg", "output", "HEADLESS-1", "mode", "560x800")
    app.find("Back to the list")
    app.open("Thesis committee form due soon", "Please send your thesis committee form")
    app.click("Move to folder", 43)
    app.find("Search folders…")
    key("Escape")
    app.gone("Search folders…")
    app.find("Correct deadline")
    key("Escape")
    app.gone("Correct deadline")
    say("Escape leaves a menu first, and then the message")

    app.open("Thesis committee form due soon", "Please send your thesis committee form")
    key("ctrl", "k")
    app.focus("Search mail")
    say("the search is found from an open message")
    run("swaymsg", "output", "HEADLESS-1", "mode", "1440x900")
    app.find("Compose")

    # Last, because a screen reader that stops turns names off for the whole desktop.
    if os.environ.get("MAILSTRONAUT_ORCA"):
        app.open("Thesis committee form due soon", "Please send your thesis committee form")
        key("ctrl", "shift", "t")
        app.focus("Message text")
        subprocess.run(["bash", str(pathlib.Path(__file__).with_name("screen-reader.sh"))], check=True, timeout=90)
        say("a screen reader reads the message aloud")
