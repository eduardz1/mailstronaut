"""From nothing to mail: the first start, an account of each kind, and its password."""

import os
import pathlib
import subprocess

from ui import BUTTON, ENTRY, App, Portal, config, copied, folder, key, say, settings, unread, wait, wheel, write

SECRET = "SYNTHETIC-DAILY-SECRET-NOT-REAL"
work = settings()["accounts"][0]
config.unlink()


def reach(app, name, role=None):
    """Go to a part of the form, which is longer than the window."""
    app.rows()
    for _ in range(40):
        node = app.find(name, role)
        _, top, _, height = node.box
        if height and top > 60 and top + height < 860:
            return node
        wheel((600, 400, 800, 100), 150 if top > 400 or not height else -150)
    raise AssertionError(f"{name!r} cannot be reached")


def fill(app, **fields):
    for name, value in fields.items():
        reach(app, name.replace("_", " "), 52 if "port" in name else (40 if "password" in name else ENTRY)).click()
        write(value, replace=True)


def choose(app, menu, choice):
    reach(app, menu).click()
    app.click(choice)


def add(app, count):
    reach(app, "Add account", BUTTON).click()
    wait(f"account {count}", lambda: config.exists() and len(settings()["accounts"]) == count)
    return settings()["accounts"][-1]


with App() as app:
    portal = Portal()
    app.find("Your name")
    app.picture("first-start")
    fill(app, Account_ID="work", Your_name="Robin Reader", Email_address="work@example.test",
         Incoming_server="localhost", IMAP_port=str(work["imap"]["port"]), Outgoing_server="localhost",
         SMTP_port=str(work["smtp"]["port"]))
    choose(app, "Outgoing security", "TLS")
    reach(app, "Advanced settings", BUTTON).click()
    fill(app, Aliases="robin@example.test")
    portal.choose(pathlib.Path(work["tls"]["caFiles"][0]), reach(app, "Browse", BUTTON).click)
    assert not config.exists()
    app.picture("filled")
    account = add(app, 1)
    assert config.stat().st_mode & 0o777 == 0o600
    for name in ("imap", "smtp", "tls", "displayName"):
        assert account[name] == work[name], (name, account[name])
    assert account["aliases"] == ["robin@example.test"] and account["userName"] == "work@example.test", account
    say("the first account can be added at once, and begins the configuration")

    # The page of the new account asks for its password, which is never shown or handed out.
    app.find("Incoming password")
    subprocess.run(["wl-copy", "untouched"], check=True)
    fill(app, Incoming_password=SECRET)
    key("ctrl", "a")
    key("ctrl", "c")
    assert copied() == "untouched"
    app.picture("password")
    assert not any(SECRET in node.name for node in app.nodes())
    app.click("Save password")
    app.find("refused the login name or the password", seconds=30)
    app.picture("refused")
    say("a refused password is said where it was entered")
    fill(app, Incoming_login="work")
    app.click("Save login names")
    wait("the login name", lambda: settings()["accounts"][0]["userName"] == "work")
    wait("its mail", unread, 30)
    app.click("Inbox", 91)
    app.arrived()
    app.open("Dinner on Friday?" if app.has("Dinner on Friday?") else "Doctoral Office", "")
    say("mail arrives once the password is saved")

    # The other two kinds need no server names.
    app.click("Settings", 91)
    for count, (provider, kind) in enumerate((("Google", "google"), ("iCloud", "icloud")), 2):
        app.click("Add account", 91)
        choose(app, "Provider", provider)
        fill(app, Account_ID=kind, Your_name="Robin Reader", Email_address=f"robin@{kind}.test")
        if kind == "google":
            app.find("Choose the registration file first")
            registration = folder / "registration.json"
            registration.write_text('{"installed": {"client_id": "made-up.apps.googleusercontent.com", "client_secret": "made-up"}}')
            portal.choose(registration, reach(app, "Choose registration file…", BUTTON).click)
        account = add(app, count)
        assert account["provider"] == kind and account["auth"]["kind"] == {"google": "oauth2", "icloud": "password"}[kind]
        app.find(f"robin@{kind}.test at ")
    references = [account["auth"]["secretRef"] for account in settings()["accounts"]]
    assert len(set(references)) == 3
    before = config.read_text()
    app.click("Add account", 91)
    choose(app, "Provider", "iCloud")
    fill(app, Account_ID="work", Your_name="Robin Reader", Email_address="robin@icloud.test")
    reach(app, "Add account", BUTTON).click()
    app.rows()
    app.picture("twice")
    assert config.read_text() == before
    portal.close()
    say("Google and iCloud can be added, and the same name cannot be used twice")

everything = pathlib.Path(os.environ["MAILSTRONAUT_SECRET_TEST_ROOT"])
for path in [app.log, config, *(everything / "data").rglob("*")]:
    assert not path.is_file() or SECRET.encode() not in path.read_bytes(), path
say("the password is in no file and in no log")
