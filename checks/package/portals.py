"""Files, passwords and links through the real desktop portals and their dialogs. It shows what the
stand-in of the other checks cannot: whether the desktop finds a file which a sandbox hands over.

    APP=flatpak/in-sandbox.sh bash checks/run.sh package/portals
"""

import os
import pathlib
import subprocess
import tempfile
import time

from ui import BUTTON, App, config, deliver, folder, key, query, run, say, unread, wait, write

home = pathlib.Path(os.environ["HOME"])
share, received = folder / "share", folder / "received"
(share / "applications").mkdir(parents=True)
(share / "applications/viewer.desktop").write_text(
    f"[Desktop Entry]\nType=Application\nName=Made-up viewer\nExec=cp %f {received}\nMimeType=application/pdf;\n")
(share / "applications/mimeinfo.cache").write_text("[MIME Cache]\napplication/pdf=viewer.desktop;\n")
portals = folder / "portals"
portals.mkdir()
(portals / "sway-portals.conf").write_text("[preferred]\ndefault=gtk\norg.freedesktop.impl.portal.Secret=gnome-keyring\n")
desktop, dialogs, keyring = os.environ["MAILSTRONAUT_PORTALS"].split()
for package in (dialogs, keyring):
    for file in pathlib.Path(package, "share/xdg-desktop-portal/portals").iterdir():
        (portals / file.name).symlink_to(file)

# The portals and the sandbox have to mean the same folder by it.
runtime = tempfile.TemporaryDirectory(prefix="mailstronaut.", dir="/tmp")
os.environ["MAILSTRONAUT_SANDBOX_RUNTIME"] = runtime.name
environment = {**os.environ, "XDG_RUNTIME_DIR": runtime.name, "XDG_DESKTOP_PORTAL_DIR": str(portals), "GTK_THEME": "Adwaita", "NO_AT_BRIDGE": "0",
               "XDG_DATA_DIRS": f"{share}:{os.environ['XDG_DATA_DIRS']}"}
running = []
for program in (f"{desktop}/libexec/xdg-permission-store", f"{desktop}/libexec/xdg-document-portal",
                f"{dialogs}/libexec/xdg-desktop-portal-gtk", f"{desktop}/libexec/xdg-desktop-portal"):
    log = (folder / f"{pathlib.Path(program).name}.log").open("w")
    running.append(subprocess.Popen([program, *(["-v"] if program.endswith("portal") else [])], env=environment, stdout=log, stderr=log))
    name = {"store": "org.freedesktop.impl.portal.PermissionStore", "gtk": "org.freedesktop.impl.portal.desktop.gtk"}.get(program.rsplit("-", 1)[1])
    name = name or ("org.freedesktop.portal.Documents" if "document" in program else "org.freedesktop.portal.Desktop")
    subprocess.run(["gdbus", "wait", "--session", "--timeout", "10", name], check=True)



def press(name):
    """Press a button of a dialog, whose place on the screen is not known."""
    for node in app.all(name, BUTTON):
        if node.name == name:
            app.bus.ask([(node.place, "org.a11y.atspi.Action", "DoAction", "i", (0,))])


config.write_text(config.read_text().replace("priority.enabled", "background.enabled = true; priority.enabled"))
try:
    with App() as app:
        app.ended = True
        if os.environ["APP"].endswith("in-sandbox.sh"):
            app.click("Settings")
            app.click("work", 91)
            app.click("Incoming password", 40)
            write("SYNTHETIC-DAILY-SECRET-NOT-REAL")
            app.click("Save password")
            wait("its mail", lambda: "Thesis committee form due soon" in unread(), 30)
            app.click("Back to mail")
            say("a sandbox gets the key for its passwords from the desktop")
        app.open("Thesis committee form due soon", "Please send your thesis committee form")
        app.click("Save committee-form.pdf", BUTTON)
        app.find("Save", BUTTON)
        app.picture("save")
        saved = wait("the file", lambda: next(home.rglob("committee-form.pdf"), None) or press("Save"))
        wait("its contents", lambda: saved.read_bytes() == b"%PDF-1.4 synthetic")
        say("a file is saved where the desktop's dialog says")
        app.click("Open committee-form.pdf", BUTTON)
        app.find("Made-up viewer")
        app.picture("open")
        wait("the other application", lambda: press("Open") or received.exists() and received.read_bytes() == b"%PDF-1.4 synthetic")
        say("another application gets a file to show")
        key("ctrl", "n")
        app.focus("To recipients")
        app.click("Attach files", BUTTON)
        app.find("Cancel", BUTTON)
        app.picture("attach")
        key("ctrl", "l")
        # The dialog looks for the file with every letter, and loses those which come too fast.
        run("wtype", "-s", "500", "-d", "30", str(saved))
        wait("the attachment", lambda: query("SELECT count(*) FROM draft_attachments") == [(1,)] or press("Attach"))
        say("a file is attached to a message")

        run("swaymsg", '[app_id="io.github.eduardz1.Mailstronaut"] kill')
        shown = lambda: "io.github.eduardz1.Mailstronaut" in run("swaymsg", "-t", "get_tree")
        wait("the window to close", lambda: not shown())
        deliver("work", "Ada Rossi <ada@example.test>", "While it was closed", "Nobody was looking.")
        wait("mail without a window", lambda: "While it was closed" in unread(), 20)
        app.use_keyboard()
        time.sleep(0.5)
        assert subprocess.run([os.environ["APP"], "--config", str(config)], timeout=20).returncode == 0
        wait("the window again", shown)
        say("mail arrives while the window is closed, and starting it again opens one")
finally:
    for process in reversed(running):
        process.terminate()
        process.wait()
    runtime.cleanup()
