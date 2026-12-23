"""The window comes back after it was closed: with the focus, and whatever keyboard there is."""

import os
import subprocess
import time

from ui import App, Portal, config, run, say, wait

config.write_text(config.read_text().replace("priority.enabled", "background.enabled = true; priority.enabled"))
os.environ["WAYLAND_DEBUG"] = "client"


def shown():
    return "io.github.eduardz1.Mailstronaut" in run("swaymsg", "-t", "get_tree")


def close():
    run("swaymsg", '[app_id="io.github.eduardz1.Mailstronaut"] kill')
    wait("the window to close", lambda: not shown())
    time.sleep(1)


def open_again(app):
    environment = {**os.environ, "XDG_ACTIVATION_TOKEN": "SYNTHETIC-TOKEN"}
    assert subprocess.run([os.environ["APP"], "--config", config], env=environment, timeout=20).returncode == 0
    wait("the window again", lambda: app.alive() and shown())
    time.sleep(1)
    app.alive()


with App() as app:
    if os.environ["APP"].endswith("in-sandbox.sh"):
        (Portal().folder / "background-answer").write_text("yes")
    app.arrived()
    close()
    app.use_keyboard()
    time.sleep(0.5)
    open_again(app)
    wait("the focus to be asked for", lambda: 'activate("SYNTHETIC-TOKEN"' in app.log.read_text())
    say("the window that comes back may take the focus")

    # Only the packages have the correction of GPUI in third-party/.
    if "target/debug" not in os.environ["APP"]:
        close()
        run("wtype", "-k", "Escape")
        open_again(app)
        app.use_keyboard()
        app.arrived()
        say("a keyboard that went away does not end the application")
    # It goes on without its window, so closing that would not end it.
    app.ended = True
