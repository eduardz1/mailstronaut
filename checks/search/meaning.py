"""Related mail in the search field, and what the model on this computer puts first. It needs the
model and a program built for speed, or reading all this mail would take minutes:

    model=$(nix build --print-out-paths --no-link .#semantic-model) app=$(nix build --print-out-paths --no-link)
    MAILSTRONAUT_TEST_MODEL_DIR=$model APP=$app/bin/.mailstronaut-wrapped_ bash checks/run.sh search/meaning
"""

import datetime
import os

from ui import ROW, App, deliver, key, query, say, unread, wait, write

months = "janvier février mars avril mai juin juillet août septembre octobre novembre décembre".split()
soon = datetime.date.today() + datetime.timedelta(days=10)
day = f"{soon.day} {months[soon.month - 1]} {soon.year}"
deliver("work", "École doctorale <ecole@example.test>", "Réinscription en école doctorale", f"Votre dossier de réinscription doit être déposé avant le {day}.", 4)
deliver("work", "Dipartimento <dip@example.test>", "Riunione del dipartimento", "La riunione è confermata per giovedì a Torino.", 3)
deliver("work", "Finance Office <money@example.test>", "Quarterly budget review", "Please review the attached budget before Friday.", 2)
deliver("work", "Library <library@example.test>", "Book return", "Your books are due back next week.", 1)


def search(words):
    key("ctrl", "k")
    write(words, replace=True)
    app.gone("Still searching")
    app.gone("Looking for related mail")
    return app.rows()


os.environ.update(MAILSTRONAUT_MODEL_DIR=os.environ["MAILSTRONAUT_TEST_MODEL_DIR"], CANDLE_NUM_THREADS="2")
with App() as app:
    app.arrived()
    wait("all mail to be read by the model", lambda: query("SELECT count(*) FROM semantic_pending")[0][0] == 0 and query("SELECT count(*) FROM search_pending")[0][0] == 0, 120)
    before = unread()
    wanted = {subject for (subject,) in query("SELECT m.subject FROM analysis a JOIN messages m ON m.id=a.message_id WHERE a.expires_at IS NOT NULL")}
    assert {"Réinscription en école doctorale", "Quarterly budget review"} <= wanted, wanted
    assert not {"Riunione del dipartimento", "Book return"} & wanted, wanted
    app.picture("attention")
    say("what asks for something is put first, in any language")

    # None of these words is in the French message.
    for words in ("conference trip", "grocery delivery"):
        key("ctrl", "k")
        write(words, replace=True)
    wait("the French message for English words", lambda: any("Réinscription" in row for row in search("reminder about doctoral school re-enrollment")[:2]))
    app.picture("related")
    assert not search('"reminder about doctoral school re-enrollment"')
    say("mail about the same thing is found in another language, and quotes ask for the words themselves")

    wait("the mail with the words first", lambda: "Quarterly budget review" in search("budegt")[0])
    key("ctrl", "l")
    key("Down")
    assert unread() == before
    say("mail with the words comes first, even misspelt, and looking for it opens nothing")

del os.environ["MAILSTRONAUT_MODEL_DIR"]
with App() as app:
    app.rows()
    wait("the words without the model", lambda: any("Quarterly budget review" in row for row in search("budget")))
    say("without its model the application searches by words")
