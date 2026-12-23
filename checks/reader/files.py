"""Files of a message: saved and opened byte for byte, and large ones only fetched when asked for."""

import os
import pathlib
import random
import re
import signal
import time

from ui import BUTTON, App, Portal, config, database, deliver, mail, query, say, unread, wait

made = random.Random(1)
medium, huge = made.randbytes(5 << 20), made.randbytes(30 << 20)
deliver("work", "Ada <ada@example.test>", "Medium report", "The medium one is attached.", files=[("rapport été.pdf", medium)])
deliver("work", "Ada <ada@example.test>", "Huge report", "The huge one is attached.", files=[("../../énorme.pdf", huge)])


def transfers():
    """How often the server sent something as large as the huge file."""
    return len(re.findall(r"body_bytes=[1-9]\d{7,}", (mail.parent / "dovecot.log").read_text()))


def previews():
    runtime = pathlib.Path(os.environ["XDG_RUNTIME_DIR"])
    return [path for place in (".", "flatpak/app/*") for path in runtime.glob(f"{place}/mailstronaut-attachment-*")]


with App() as app:
    app.arrived()
    portal = Portal()
    opened = portal.folder / "opened-bytes"
    size = sum(path.stat().st_size for path in database.parent.rglob("*") if path.is_file())
    assert size < 25 << 20, size
    app.open("Medium report", "The medium one")
    target = portal.folder / "medium.pdf"
    asked = portal.choose(target, lambda: app.click("Save rapport été.pdf", BUTTON))
    assert (asked["method"], asked["suggested"]) == ("SaveFile", "rapport été.pdf"), asked
    wait("the file", lambda: target.exists() and target.read_bytes() == medium)
    portal.choose(target, lambda: app.click("Open rapport été.pdf", BUTTON))
    wait("the other application", lambda: opened.exists() and opened.read_bytes() == medium)
    assert len(previews()) == 1
    say("a file is saved and opened as it was sent")

    app.open("Huge report", "The huge one")
    app.rows()
    assert transfers() == 0
    name = next(node.name for node in app.all("Save ", BUTTON) if "norme" in node.name).removeprefix("Save ")
    assert "/" not in name, name
    for answer in ("cancel", "deny"):
        portal.choose(answer, lambda: app.click(f"Save {name}", BUTTON))
        time.sleep(1)
        assert transfers() == 0
    target = portal.folder / "huge.pdf"
    asked = portal.choose(target, lambda: app.click(f"Save {name}", BUTTON))
    assert asked["suggested"] == name, asked
    wait("the large file", lambda: target.exists() and target.stat().st_size == len(huge), 30)
    assert target.read_bytes() == huge and transfers() == 1
    portal.choose(target, lambda: app.click(f"Open {name}", BUTTON))
    wait("the other application", lambda: opened.read_bytes() == huge, 30)
    say("a large one stays on the server until it is saved or opened")

    # The answer to a question that was asked for an account which is gone since.
    target = portal.folder / "late.pdf"
    target.write_text("mine")
    portal.process.send_signal(signal.SIGSTOP)
    app.click(f"Save {name}", BUTTON)
    config.write_text("{ schemaVersion = 1; accounts = [ ]; }")
    app.reload()
    app.gone("Save ", BUTTON)
    (portal.folder / "chooser-answer").write_text(target.as_uri())
    portal.process.send_signal(signal.SIGCONT)
    time.sleep(3)
    assert target.read_text() == "mine"
    say("nothing is saved for an account that was taken away")
assert not previews()
say("copies for other applications are removed at the end")
