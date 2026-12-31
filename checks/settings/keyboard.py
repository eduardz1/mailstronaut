"""The shortcuts in Settings: every one is listed, a change is written to keymap.nix and works at
once, one in the file works as well, and a file of somebody else is left alone."""

from ui import BUTTON, ENTRY, App, config, copied, key, say, unread, wait, write

keymap = config.parent / "keymap.nix"


def search(words):
    app.click("Search the shortcuts", ENTRY)
    write(words, replace=True)
    wait(f"{words!r} to be searched", lambda: app.find("Search the shortcuts", ENTRY).text == words)


def change(title, words=None):
    """Open the dialog of the first command that is found."""
    search(words or title)
    app.still(title)
    app.find(title).click()
    app.click("Change…", BUTTON)
    app.focus("New shortcut")


def closed():
    app.gone("New shortcut")


with App() as app:
    app.arrived()
    key("F1")
    app.find("Search the shortcuts")
    assert not keymap.exists()
    change("Toggle star")
    app.still("New shortcut")
    app.picture("shortcut")
    key("ctrl", "shift", "y")
    app.click("Save", BUTTON)
    closed()
    text = wait("the file", lambda: keymap.exists() and keymap.read_text())
    assert '"ctrl-shift-y" = "mailstronaut::ToggleStar";' in text and '"alt-s" = null;' in text, text
    app.find("Changed")
    app.picture("shortcuts")
    say("a change is written as Nix, with what no longer holds")

    keymap.write_text(text.replace('"alt-s" = null;', '"alt-s" = null; "ctrl-j" = "mailstronaut::ToggleRead";'))
    app.reload()
    key("ctrl", "1")
    app.open("Accepted: Budget review", "has accepted")
    before = unread()
    key("ctrl", "j")
    wait("the other key to work", lambda: unread() != before)
    say("what one writes into the file works after it is read again")

    key("F1")
    change("Toggle star")
    app.click("Reset", BUTTON)
    closed()
    wait("the file", lambda: "ToggleStar" not in keymap.read_text())
    assert '"ctrl-j" = "mailstronaut::ToggleRead";' in keymap.read_text(), keymap.read_text()
    say("a command can have its own keys again, and the others stay")

    search("toggle star")
    app.click("Search by pressing keys", BUTTON)
    app.focus("Keys to search for")
    key("alt", "e")
    app.find("Archive")
    app.gone("Toggle star")
    key("Escape")
    app.focus("Search the shortcuts")
    app.find("Toggle star")
    key("Return")
    app.focus("New shortcut")
    key("alt", "e")
    app.find("Saving takes these keys from: Archive (Everywhere).")
    app.picture("clash")
    key("Escape")
    closed()
    say("keys can be looked up, and it is said who loses them")

    keymap.write_text('{ bindings = [ { keys = { "ctrl-j" = "mailstronaut::Nothing"; }; } ]; }')
    app.reload()
    app.find("there is no command")
    say("a mistake in the file is named")

    own = '{ mode = "vim"; }\n'
    keymap.write_text(own)
    app.reload()
    app.find("You wrote this file yourself")
    change("Toggle star")
    key("ctrl", "shift", "y")
    app.click("Copy as Nix", BUTTON)
    closed()
    assert keymap.read_text() == own
    assert 'mode = "vim"' in copied() and "ToggleStar" in copied()
    say("a file that is not ours is only read, and the change can be copied into it")
