#!/usr/bin/env bash
# Run by checks/run.sh: typing misspelled queries into the real search field,
# against mail fetched from a real server. All mail is synthetic.
set -euo pipefail
binary=$(realpath "${1:?prebuilt application}")
root=$(realpath "${2:?private fixture root}")
[[ $DBUS_SESSION_BUS_ADDRESS == "unix:path=$root/runtime/bus" ]]
[[ $XDG_DATA_HOME == "$root/data" ]]
artifacts="$root/search-gui"
mkdir -p "$artifacts"
database="$XDG_DATA_HOME/mailstronaut/mail.sqlite3"
imap_user=synthetic-smtp-user
imap_password=SYNTHETIC-SMTP-SECRET-NOT-REAL
# shellcheck source-path=SCRIPTDIR
# shellcheck source=../sync/dovecot.sh
source "$(dirname "${BASH_SOURCE[0]}")/../sync/dovecot.sh"
message() {
  seed_message "$1" <<MAIL
From: $2 <$1@example.test>
To: reader@example.test
Subject: $3
Message-ID: <$1@example.test>
Date: $(date -R)
Content-Type: text/plain; charset=utf-8

$4
MAIL
}
french_body='Votre dossier de réinscription doit être déposé avant le 15 novembre.'
if [[ ${MAILSTRONAUT_LITERAL_SNIPPET:-0} == 1 ]]; then
  french_body+=" $(printf 'Texte du préambule. %.0s' {1..80}) Votre certificat d’éligibilité est disponible."
fi
message french 'École doctorale' 'Réinscription en école doctorale' "$french_body"
message italian 'Dipartimento' 'Riunione del dipartimento' 'La riunione è confermata per giovedì a Torino.'
message english 'Finance Office' 'Quarterly budget review' 'Please review the attached budget before Friday.'
message other 'Library' 'Book return' 'Your books are due back next week.'
# Oldest first in the list order, so that the French notice is never first by accident.
touch -d '4 hours ago' "$mail_root/new/french.synthetic"
touch -d '3 hours ago' "$mail_root/new/italian.synthetic"
touch -d '2 hours ago' "$mail_root/new/english.synthetic"
touch -d '1 hour ago' "$mail_root/new/other.synthetic"
expected_messages=4
if [[ ${MAILSTRONAUT_SEARCH_SCOPE:-0} == 1 ]]; then
  message scoped 'Inbox colleague' 'Scopebudget note for you' 'An older inbox match behind many newer Sent matches.'
  touch -d '5 hours ago' "$mail_root/new/scoped.synthetic"
  python3 - "$mail_root" <<'PYTHON'
import email.utils,pathlib,sys,time
root=pathlib.Path(sys.argv[1])/'.Sent'
for part in ('new','cur','tmp'): (root/part).mkdir(parents=True,exist_ok=True)
for i in range(1005):
    (root/'new'/f'scope-{i}.synthetic').write_text(
        f'From: Archive colleague <archive@example.test>\nTo: reader@example.test\nSubject: Scopebudget sent {i}\n'
        f'Message-ID: <scope-sent-{i}@example.test>\nDate: {email.utils.formatdate(time.time(),usegmt=True)}\n\n'
        f'Synthetic Sent match {i}.\n')
PYTHON
  expected_messages=1010
fi
dovecot_start
ca=$(realpath crates/mailstronaut-mail/tests/certs/ca.pem)
config="$artifacts/config.nix"
cat > "$config" <<NIX
{
  schemaVersion = 1;
  managed = true;
  appearance = "light";
  sync.pollSeconds = 3600;
  accounts = [{
    id = "dovecot-synthetic";
    provider = "manual";
    address = "reader@example.test";
    displayName = "Synthetic reader";
    userName = "$imap_user";
    imap = { host = "localhost"; port = $imap_port; security = "tls"; };
    smtp = { host = "localhost"; port = $imap_port; security = "tls"; };
    tls.caFiles = [ "$ca" ];
    auth = { kind = "password"; secretRef = "dovecot-password"; };
  }];
}
NIX
printf '%s' "$imap_password" | secret-tool store --label='Synthetic search fixture' \
  application "$(cat assets/app-id)" account dovecot-synthetic reference dovecot-password purpose password
# shellcheck source-path=SCRIPTDIR
# shellcheck source=../wayland-session.sh
source "$(dirname "${BASH_SOURCE[0]}")/../wayland-session.sh"
cleanup() {
  session_cleanup
  dovecot_cleanup
}
trap cleanup EXIT

query() { python3 -c 'import sqlite3,sys; print(sqlite3.connect(sys.argv[1]).execute(sys.argv[2]).fetchone()[0])' "$database" "$1" 2>/dev/null; }
await() {
  local what=$1 expected=$2 sql=$3
  for _ in {1..450}; do
    [[ $(query "$sql" || true) == "$expected" ]] && { printf 'OK: %s\n' "$what"; return 0; }
    kill -0 "$app"; sleep .2
  done
  printf 'Timed out waiting for: %s (last value %s)\n' "$what" "$(query "$sql" || true)" >&2
  return 1
}
seen_subjects() {
  query "SELECT COALESCE(group_concat(m.subject,' | '),'') FROM messages m JOIN effective_memberships s ON s.message_id=m.id WHERE s.seen=1"
}
# Replace what is in the search field with this text, as a person would.
type_query() {
  press 'Search mail' entry
  sleep .3
  wtype -s 100 -M ctrl a -m ctrl -k BackSpace -s 200
  wtype -s 80 "$1"
  sleep 2.5
}
# Opening the first row is what proves which row came first: it sets Seen on that message.
open_first_row() {
  press ' · ' row
  sleep 1
}
expect_opened() {
  for _ in {1..50}; do [[ $(seen_subjects) == *"$1"* ]] && break; sleep .2; done
  [[ $(seen_subjects) == *"$1"* ]] || { printf 'Expected the first row to be "%s"; seen: %s\n' "$1" "$(seen_subjects)" >&2; return 1; }
  printf 'OK: %s\n' "$2"
}

index="$XDG_DATA_HOME/mailstronaut/search"
# Capture a valid empty index exactly as a separate application process creates it.
cp "$config" "$artifacts/account.nix"
printf '{ schemaVersion = 1; accounts = []; }\n' > "$config"
start empty
for _ in {1..100}; do [[ -f "$index/meta.json" ]] && break; kill -0 "$app"; sleep .1; done
[[ -f "$index/meta.json" ]]
close_window
cp -a "$index" "$artifacts/empty-index"
cp "$artifacts/account.nix" "$config"
start initial
await 'the configured folders were cached' "$expected_messages" 'SELECT count(*) FROM messages'
await 'everything was indexed' 0 'SELECT count(*) FROM search_pending'
sleep 1

if [[ ${MAILSTRONAUT_LITERAL_SNIPPET:-0} == 1 ]]; then
  type_query 'eligibilite'
  capture literal-body
  [[ $(query 'SELECT count(*) FROM memberships WHERE seen=1') == 0 ]]
  # The query has no match in the subject or ordinary preview. In the list,
  # require the theme-colored lettering in the actual native body excerpt.
  magick "$artifacts/literal-body.png" -crop 330x700+216+60 -depth 8 RGB:- | python3 -c '
import sys
pixels = sys.stdin.buffer.read()
assert sum(b > r + 35 and b > g + 10 for r, g, b in zip(pixels[0::3], pixels[1::3], pixels[2::3])) >= 8
'
fi

type_query 'reinscripton'
capture typo
[[ $(query 'SELECT count(*) FROM memberships WHERE seen=1') == 0 ]]
printf '%s\n' 'OK: searching and listing results set no Seen flag'
open_first_row
capture typo-opened
expect_opened 'Réinscription' 'a misspelled, accent-free word found the French notice'

type_query 'riunone giovdi'
open_first_row
expect_opened 'Riunione' 'two misspelled Italian words found the Italian message'

type_query 'from:finance subject:budg'
capture fields
open_first_row
expect_opened 'Quarterly budget review' 'field names and a word beginning found the English message'

if [[ ${MAILSTRONAUT_SEARCH_SCOPE:-0} == 1 ]]; then
  type_query 'scopebudget'
  capture scoped-inbox
  [[ $(query 'SELECT count(*) FROM memberships WHERE seen=1') == 3 ]]
  open_first_row
  expect_opened 'Scopebudget note for you' 'an older inbox match survives 1005 newer Sent matches'
  [[ $(query "SELECT count(*) FROM memberships s JOIN folders f ON f.id=s.folder_id WHERE s.seen=1 AND f.name='Sent'") == 0 ]]
  # The same query in Sent must show Sent mail, without opening any inbox sibling.
  press submenu button
  press Sent place
  sleep 1
  capture scoped-sent
  open_first_row
  [[ $(query "SELECT count(*) FROM memberships s JOIN folders f ON f.id=s.folder_id WHERE s.seen=1 AND f.name='Sent'") == 1 ]]
  press Inbox place
  sleep .5
  type_query 'scopebudegt'
  capture scoped-typo
  open_first_row
  [[ $(query 'SELECT count(*) FROM memberships WHERE seen=1') == 5 ]]
  printf '%s\n' 'OK: scoped exact/typo search and folder switching preserve explicit-open Seen'
fi

type_query 'zzzzzzzzzz'
capture nothing

# Mail arriving now becomes searchable without touching anything.
message delivered 'Latecomer' 'Unmistakable xylophone notice' 'Delivered while the application is running.'
await 'the new delivery was cached' "$((expected_messages + 1))" 'SELECT count(*) FROM messages'
await 'the new delivery was indexed' 0 'SELECT count(*) FROM search_pending'
type_query 'xylofone'
capture delivered
open_first_row
expect_opened 'xylophone' 'a delivery that arrived while running is searchable'
close_window

# The index is only derived data: with it gone, it fills itself again from the store.
mv "$index" "$artifacts/original-index"
start rebuilt
await 'the index rebuilt itself' 0 'SELECT count(*) FROM search_pending'
sleep 1
type_query 'subject:returm'
[[ $(seen_subjects) != *'Book return'* ]]
capture rebuilt
open_first_row
expect_opened 'Book return' 'a misspelled word found a previously unread original after rebuild'
wtype -M alt -k u -m alt
book_seen="SELECT count(*) FROM effective_memberships s JOIN messages m ON m.id=s.message_id WHERE m.subject='Book return' AND s.seen=1"
await 'the reader marked the original unread again' 0 "$book_seen"
close_window

# Model interruption between creating Tantivy's metadata and requeuing SQLite.
mv "$index" "$artifacts/rebuilt-index"
cp -a "$artifacts/empty-index" "$index"
[[ $(query 'SELECT count(*) FROM search_pending') == 0 ]]
start interrupted
type_query 'subject:returm'
capture interrupted-rebuild
[[ $(query "$book_seen") == 0 ]]
open_first_row
await 'an existing empty index refilled and opened the exact original' 1 "$book_seen"
close_window

if grep -l "$imap_password" "$artifacts"/*-app.log > /dev/null; then
  printf '%s\n' 'Synthetic credential appeared in an application log' >&2; exit 1
fi
if grep -Eil 'panicked at|fatal error' "$artifacts"/*-app.log > /dev/null; then
  printf '%s\n' 'Application reported a runtime failure' >&2; exit 1
fi
printf 'Native search acceptance: %s\n' "$artifacts"
