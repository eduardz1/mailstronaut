"""A keyring that is still locked after login, as it is when one logs in with a fingerprint."""

import json
import os
import subprocess

from ui import BUTTON, App, Bus, deliver, folder, run, say, unread, wait

password = "mailstronaut-synthetic-fixture-only"
place, service = ("org.freedesktop.secrets", "/org/freedesktop/secrets"), "org.freedesktop.Secret.Service"
bus = Bus(os.environ["DBUS_SESSION_BUS_ADDRESS"])
collection = bus.ask([(place, service, "ReadAlias", "s", ("default",))])[0][0]
prompter = subprocess.Popen([os.environ["MAILSTRONAUT_PROMPTER"]], env={**os.environ, "GTK_THEME": "Adwaita"},
                            stdout=(folder / "prompter.log").open("w"), stderr=subprocess.STDOUT)


def locked():
    question = ((place[0], collection), "org.freedesktop.DBus.Properties", "Get", "ss", ("org.freedesktop.Secret.Collection", "Locked"))
    return bus.ask([question])[0][0][1]


def lock():
    bus.ask([(place, service, "Lock", "ao", ([collection],))])
    wait("the lock", locked)


def asked():
    """Where the desktop's question is on the screen, if there is one."""
    left = [json.loads(run("swaymsg", "-t", "get_tree"))]
    while left:
        window = left.pop()
        if window.get("app_id") == "gcr-prompter":
            return window["rect"]
        left += window["nodes"] + window["floating_nodes"]
    return None


def answer():
    box = wait("the question for the password", asked)
    run("wtype", "-s", "500", "-d", "10", password)
    app.picture("asked")
    # The button at its lower right.
    app.press(box["x"] + box["width"] - 48, box["y"] + box["height"] - 22)
    wait("the keyring to open", lambda: not locked())


try:
    lock()
    with App() as app:
        app.find("is locked")
        app.picture("locked")
        app.find("Unlock", BUTTON)
        assert not asked() and not unread()
        say("a locked keyring is only reported, and nothing asks for its password")

        # Another program needs a password first.
        prompt = bus.ask([(place, service, "Unlock", "ao", ([collection],))])[0][1]
        bus.ask([((place[0], prompt), "org.freedesktop.Secret.Prompt", "Prompt", "s", ("",))])
        answer()
        app.arrived()
        app.gone("is locked")
        say("mail arrives by itself once it is unlocked")

        lock()
        deliver("work", "Ada <ada@example.test>", "While it was locked", "Hello")
        app.find("is locked")
        app.click("Unlock", BUTTON)
        answer()
        app.find("While it was locked")
        app.gone("is locked")
        say("the button asks for the password, and then the mail arrives")
finally:
    prompter.kill()
