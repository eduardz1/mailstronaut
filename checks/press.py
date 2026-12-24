"""Click something by its name in an application that is running: see `press` in wayland-session.sh."""

import os
import sys
import time

from ui import BUTTON, ENTRY, ITEM, NUMBER, PLACE, ROW, SWITCH, App, Bus, pointer, wait

kinds = {"button": BUTTON, "row": ROW, "item": ITEM, "entry": ENTRY, "number": NUMBER, "place": PLACE, "switch": SWITCH}


class Running(App):
    def __init__(self):
        self.bus = Bus(os.environ["A11Y_ADDRESS"])
        if len(self.nodes()) <= 5:
            self.listen(False)
            self.listen(True)
            wait("the names of what is on the screen", lambda: len(self.nodes()) > 5)

    def alive(self):
        return True


how = sys.argv.pop(1) if sys.argv[1].startswith("--") else None
name, *rest = sys.argv[1:]
role = next((kinds[word] for word in rest if word in kinds), None)
app = Running()
try:
    if how == "--gone":
        app.gone(name, role)
    elif how == "--hover":
        left, top, width, height = app.still(name, role).box
        pointer("set", left + width // 2, top + height // 2)
    else:
        node = app.still(name, role)
        if "last" in rest:
            node = [other for other in app.all(name, role) if other.name == node.name][-1]
        node.click("button3" if "right" in rest else "button1")
    time.sleep(0.2)
except AssertionError as problem:
    sys.exit(f"{problem}. On the screen:\n" + "\n".join(f"  {node.role} {node.box} {node.name!r}" for node in app.nodes() if node.name))
