"""Animations: with them there are pictures between two views, and without them there are none."""

import subprocess
import time

from ui import ROW, App, config, key, say, wait


def between(app):
    """How many other pictures there are from an open message until the list is back."""
    app.click("Seminar tomorrow", ROW)
    app.find("Back to the list")
    app.rows()
    time.sleep(1)
    app.listen(False)
    seen, until = [], time.monotonic() + 0.8
    key("Escape")
    while time.monotonic() < until:
        picture = subprocess.run(["grim", "-t", "ppm", "-"], stdout=subprocess.PIPE, check=True).stdout
        if picture not in seen:
            seen.append(picture)
    app.listen(True)
    app.gone("Back to the list")
    return len(seen) - 1


original = config.read_text()
with App() as app:
    app.arrived()
    for animations, fits in (("on", lambda count: count > 2), ("off", lambda count: count <= 1), ("on", lambda count: count > 2)):
        config.write_text(original.replace("schemaVersion = 1;", f'schemaVersion = 1; animations = "{animations}";', 1))
        app.reload()
        app.rows()
        wait(f"animations to be {animations}", lambda: fits(between(app)), 20)
        say(f"animations are {animations}")
