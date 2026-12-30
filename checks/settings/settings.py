"""Settings: nothing is written until it is saved, and never over what somebody else wrote."""

import pathlib

from ui import BUTTON, ENTRY, App, Portal, config, copied, folder, key, run, say, settings, unread, wait, write

import os

program = os.environ["APP"]
SLIDER = 51


def show(app, words):
    """Search in Settings, which leaves only what was searched for on the page."""
    app.click("Search...", ENTRY)
    write(words, replace=True)
    wait(f"{words!r} to be searched", lambda: app.find("Search...", ENTRY).text == words)
    app.rows()


def switch(app, name):
    show(app, name)
    app.click(name, 62)


def number(app, name, value):
    show(app, name)
    app.click(name, 52)
    write(value, replace=True)
    key("Return")


def clock(app, name, value):
    show(app, name)
    app.rows()
    wait(name, lambda: app.all(role=12))[0].press_left()
    write(value)


def exported():
    return run(program, "config", "export", "--path", config)


original = config.read_text()
with App() as app:
    app.arrived()
    before = unread()
    key("ctrl", "comma")
    clock(app, "Morning", "1030")
    switch(app, "Include message previews")
    app.find("Discard changes")
    assert config.read_text() == original
    app.click("Discard changes")
    app.gone("Discard changes")
    app.click("Search...", ENTRY)
    clock(app, "Morning", "1030")
    clock(app, "Evening", "1915")
    show(app, "time zone")
    app.rows()
    app.all(role=11)[-1].click()
    write("Rome")
    key("Down")
    key("Return")
    key("Escape")
    switch(app, "Include message previews")
    switch(app, "Notify me about new mail and reminders")
    switch(app, "Keep running after closing")
    show(app, "Animations")
    app.click("Animations: System")
    app.click("Off", 35)
    show(app, "Window opacity")
    app.click("Window opacity", SLIDER)
    key("Left")
    opacity = app.find("%").name
    switch(app, "Opaque when maximised or full screen")
    number(app, "Poll interval", "120")
    number(app, "History limit", "30")
    show(app, "appearance")
    app.click("Theme: Light")
    app.click("Dark", 35)
    assert config.read_text() == original
    app.picture("staged")
    app.click("Save preferences")
    wait("the file to be written", lambda: config.read_text() != original)
    saved = settings()
    assert saved["animations"] == "off"
    assert opacity == f"{saved['theme']['opacity']:.0%}" and 0.3 < saved["theme"]["opacity"] < 0.6, (opacity, saved["theme"])
    assert not saved["theme"]["opaqueWhenMaximized"]
    assert saved["appearance"] == "dark" and saved["timeZone"] == "Europe/Rome"
    assert saved["reminders"] == {"morning": "10:30", "evening": "19:15"}, saved["reminders"]
    assert saved["notifications"] == {"enabled": False, "showPreview": True}, saved["notifications"]
    assert saved["sync"]["pollSeconds"] == 120 and saved["sync"]["initialDays"] == 30 and saved["background"]["enabled"]
    assert [account["id"] for account in saved["accounts"]] == ["work", "home"]
    assert config.stat().st_mode & 0o777 == 0o600
    say("changes wait until they are saved, and can be discarded")

    # The whole configuration as text, to copy or to keep in a file.
    portal = Portal()
    key("ctrl", "shift", "e")
    app.click("Copy settings as Nix")
    assert copied() == exported()
    app.click("Settings as Nix")
    write("this must not get in")
    key("ctrl", "a")
    key("ctrl", "c")
    assert copied() == exported()
    target = portal.folder / "export · été.nix"
    for answer in ("cancel", "deny", target):
        assert not target.exists()
        portal.choose(answer, lambda: app.click("Save…"))
    wait("the file", target.exists)
    assert target.read_text() == exported() and target.stat().st_mode & 0o777 == 0o600
    run(program, "config", "check", "--path", target)
    target.write_text("{ mine = true; }")
    portal.choose(target, lambda: app.click("Save…"))
    app.rows()
    assert target.read_text() == "{ mine = true; }"
    key("Escape")
    app.gone("Close", BUTTON)
    say("the configuration can be copied and saved, and no file is replaced")

    # Home Manager wrote the file after these settings were read: saving must not undo that.
    switch(app, "Include message previews")
    declared = folder / "declared.nix"
    declared.write_text('{ schemaVersion = 1; appearance = "light"; }')
    run(program, "config", "reconcile", "--declared", declared, "--path", config)
    newer = config.read_text()
    app.click("Save preferences")
    app.find("Discard changes")
    app.rows()
    assert config.read_text() == newer
    app.reload()
    app.gone("Discard changes")
    assert settings()["appearance"] == "light" and settings()["sync"]["pollSeconds"] == 120
    say("what Home Manager wrote in the meantime is kept")

    # A file with a mistake leaves what worked before in place.
    good = exported()
    config.write_text("{ schemaVersion = 99; }")
    app.reload()
    app.rows()
    key("ctrl", "shift", "e")
    app.click("Copy settings as Nix")
    assert copied() == good
    key("Escape")
    app.gone("Close", BUTTON)
    config.write_text(newer)
    app.reload()

    app.rows()
    app.click("Clear")
    wait("the pages", lambda: app.all("work", 91))
    max((node for node in app.all("work", 91) if node.name == "work"), key=lambda node: node.box[0]).click()
    app.click("Incoming login")
    write("another-login", replace=True)
    app.click("Outgoing login")
    write("sending-login", replace=True)
    app.click("Save login names")
    wait("the login names", lambda: settings()["accounts"][0]["userName"] == "another-login")
    assert settings()["accounts"][0]["smtpUserName"] == "sending-login"
    say("the names to sign in with can be changed")

    # A file which is written elsewhere is only shown.
    for source in (config.read_text().replace("managed = false;", "managed = true;"), "{ schemaVersion = 1; sync.automatic = false; }"):
        config.write_text(source)
        app.reload()
        app.rows()
        show(app, "Include message previews")
        app.find("Include message previews", 62).click()
        app.rows()
        assert not app.has("Save preferences", BUTTON) or not app.has("Discard changes")
        assert config.read_text() == source
    assert unread() == before
    say("a configuration that is kept elsewhere is not written")
