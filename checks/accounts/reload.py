"""The configuration is read again in the middle of things: with a mistake in it, while somebody
types something about an account, and with changes that wait for the server."""

import os
import pathlib
import re
import shutil
import signal
import subprocess
import time

from ui import BUTTON, ENTRY, ROW, App, config, deliver, folder, key, mail, query, say, wait, write

server = pathlib.Path(os.environ["dovecot_root"]) / "dovecot.conf"


def stop():
    base = re.search(r"^base_dir = (.*)$", server.read_text(), re.M)[1]
    process = int(pathlib.Path(base, "master.pid").read_text())
    os.kill(process, signal.SIGTERM)
    wait("the server to stop", lambda: not pathlib.Path(base, "master.pid").exists())


def archived():
    return any(b"committee form" in path.read_bytes() for path in (mail / "work" / ".Archive").rglob("*,*"))


good = config.read_text()
with App() as app:
    app.arrived()
    line = len(good.split("schemaVersion")[0].splitlines()) + 1
    config.write_text(good.replace("schemaVersion", "appearance = ;\nschemaVersion", 1))
    app.reload()
    app.find(f"there is a mistake on line {max(line - 1, 1)}")
    app.picture("mistake")
    # Mail that arrives draws the list anew.
    deliver("work", "Ada Rossi <ada@example.test>", "Just now", "Hello.")
    app.find("Just now", ROW)
    assert app.has("there is a mistake on line")
    config.write_text(good.replace("schemaVersion", "colour = 1; schemaVersion", 1))
    app.reload()
    app.find("there is no setting called colour")
    app.rows()
    config.write_text(good)
    app.reload()
    app.gone("there is no setting")
    say("a mistake is told by its line or its name, and the mail stays")

    key("ctrl", "comma")
    page = max(wait("the account", lambda: app.all("work", 91)), key=lambda node: node.box[0])
    page.click()
    app.click("Incoming login", ENTRY)
    write("half")
    typed = lambda: "half" in app.find("Incoming login", ENTRY).text
    wait("the letters", typed)
    config.write_text(good.replace("priority.enabled", "sync.pollSeconds = 600; priority.enabled", 1))
    app.reload()
    time.sleep(1)
    assert typed()
    app.picture("typed")
    say("what is being typed about an account stays there")

    app.click("Back to mail")
    app.arrived()
    stop()
    app.click("Doctoral Office", ROW)
    app.click("Archive", BUTTON)
    wait("the change to wait", lambda: query("SELECT count(*) FROM pending_moves") == [(1,)], 20)
    authority = re.search(r'caFiles = \[ "([^"]*)"', good)[1]
    shutil.copy(authority, folder / "another.pem")
    config.write_text(good.replace(authority, str(folder / "another.pem")))
    app.reload()
    server_process = subprocess.Popen(["dovecot", "-F", "-c", server], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        time.sleep(1)
        key("ctrl", "r")
        wait("the message in the archive", archived, 30)
        app.rows()
        assert not app.has("Thesis committee", ROW)
    finally:
        server_process.terminate()
    say("changes made without the server reach it, also when a detail of the account is another by then")
