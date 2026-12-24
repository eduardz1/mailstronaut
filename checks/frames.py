"""How long the application takes for a frame on a real screen, without a build of its own:

    WAYLAND_DEBUG=client mailstronaut --demo 2>&1 | python3 checks/frames.py

Scroll and open messages, then close the window. A screen with 240 Hz leaves 4.17 ms for each. The time is
from when the desktop asks for a frame until it is handed over. When nothing is to be drawn then, the next
one is counted as after a rest: its time says how long the rest was."""

import re
import statistics
import sys

line = re.compile(r"\[(\d+):(\d+):(\d+\.\d+)\].*?(wl_callback#\d+\.done|-> wl_surface[#@]\d+\.commit)\(")
asked, times = None, []
for found in filter(None, map(line.search, sys.stdin)):
    hours, minutes, seconds, event = found.groups()
    now = (int(hours) * 3600 + int(minutes) * 60 + float(seconds)) * 1000
    if event.endswith("done"):
        asked = now
    elif asked is not None:
        times.append(now - asked)
        asked = None
rests = sum(time > 100 for time in times)
times = [time for time in times if time <= 100]
if len(times) < 100:
    sys.exit(f"Only {len(times)} frames were drawn: use the application for a while.")
parts = statistics.quantiles(times, n=100)
print(f"{len(times)} frames: median {parts[49]:.2f} ms, 95 % {parts[94]:.2f}, 99 % {parts[98]:.2f}, longest {max(times):.2f}; "
      f"{sum(time > 1000 / 240 for time in times)} took more than 4.17 ms, {rests} came after a rest")
