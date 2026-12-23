"""One application at a time: a second start brings back the first, and asks nothing else of it."""

import os
import shutil
import signal
import subprocess

from ui import App, Bus, config, folder, run, say, unread, wait

program = os.environ["APP"]
hidden = {name: value for name, value in os.environ.items() if not name.startswith("WAYLAND_")}


def start(*arguments, **environment):
    """Start it again, without a display to open a window on."""
    return subprocess.run([program, *arguments], env={**hidden, **environment}, timeout=15, capture_output=True, text=True)


def owner():
    place = ("org.freedesktop.DBus", "/org/freedesktop/DBus"), "org.freedesktop.DBus"
    return bus.ask([(*place, "GetConnectionUnixProcessID", "s", ("io.github.eduardz1.Mailstronaut",))])[0][0]


def windows():
    return run("swaymsg", "-t", "get_tree").count('"app_id": "io.github.eduardz1.Mailstronaut"')


with App() as app:
    app.arrived()
    bus, before = Bus(os.environ["DBUS_SESSION_BUS_ADDRESS"]), unread()
    for _ in range(5):
        assert start("--config", config).returncode == 0
    assert owner() == app.process.pid and windows() == 1 and unread() == before
    say("starting it again finds the one that runs, and reads no message")

    # Home Manager replaces a link in the place of the file.
    for generation in "ab":
        copy = folder / f"generation-{generation}.nix"
        shutil.copy(config, copy)
        config.unlink()
        config.symlink_to(copy)
        assert start("--config", config).returncode == 0
    other = folder / "other.nix"
    shutil.copy(config, other)
    refused = start("--config", other)
    assert refused.returncode and "configuration differs" in refused.stderr, refused.stderr
    assert start("--demo").returncode
    refused = start("--config", config, DBUS_SESSION_BUS_ADDRESS="unix:path=/nowhere")
    assert refused.returncode and "session bus is unavailable" in refused.stderr, refused.stderr
    assert owner() == app.process.pid and windows() == 1 and unread() == before
    say("another configuration, the demo and a session without a bus are refused")

with App() as app:
    wait("it to have the name", lambda: owner() == app.process.pid)
    assert unread() == before
    # Without the bus nothing stops a second copy from working on the same mail.
    os.kill(int((folder.parent / "bus.pid").read_text()), signal.SIGTERM)
    wait("it to end with the session", lambda: app.process.poll() is not None)
    log = app.log.read_text()
    assert "session bus closed" in log and "panicked" not in log, log
    say("it ends together with the session")
    app.ended = True
