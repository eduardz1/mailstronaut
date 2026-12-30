"""A large mailbox that the model has not read: it asks before it is busy for long, says how far it is,
and stops when it is told to. It needs the model:

    MAILSTRONAUT_TEST_MODEL_DIR=$(nix build --print-out-paths --no-link .#semantic-model) bash checks/run.sh search/older
"""

import os

from ui import BUTTON, PLACE, App, deliver, key, query, say, wait

MANY = 1100
for number in range(MANY):
    deliver("work", f"Sender {number % 40} <sender{number % 40}@example.test>", f"Old minutes {number}", f"These are the notes of meeting {number} about the observatory and its budget.", 24 * (60 + number))

os.environ.update(MAILSTRONAUT_MODEL_DIR=os.environ["MAILSTRONAUT_TEST_MODEL_DIR"], CANDLE_NUM_THREADS="1")
left = lambda: query("SELECT count(*) FROM semantic_pending")[0][0]
QUESTION = "Search can also find mail by what it is about"

with App() as app:
    app.arrived()
    app.find("Read older mail", BUTTON, 180)
    assert app.has(QUESTION)
    assert left() >= MANY, left()
    app.picture("question")
    say("much older mail is not read before the reader has agreed")

    app.click("Not now", BUTTON)
    app.gone(QUESTION)
    before = left()

with App() as app:
    app.arrived()
    deliver("work", "Ada <ada@example.test>", "A new message", "This one is new, and so it is read by the model at once.", 0)
    key("ctrl", "r")
    app.find("A new message", seconds=20)
    wait("the new message to be read", lambda: not query("SELECT 1 FROM semantic_pending q JOIN messages m ON m.id=q.message_id WHERE m.subject='A new message'"), 60)
    assert left() == before and not app.has(QUESTION), (left(), before)
    say("the answer is remembered, and new mail is read nevertheless")

    key("ctrl", "comma")
    app.click("Toggle General submenu", BUTTON)
    app.click("On this device", PLACE)
    app.click("Read older mail", BUTTON)
    wait("older mail to be read", lambda: left() < before, 30)
    app.click("Back to mail", BUTTON)
    app.find("Reading older mail for search", seconds=20)
    app.picture("reading")
    app.click("Pause reading older mail", BUTTON)
    app.gone("Reading older mail for search")
    rest = left()
    assert 0 < rest < before, rest
    say("it says how far it is, and can be paused")
