#!/usr/bin/env bash
# Called only by credentials.sh: related mail in the one native search field, and what the local
# model puts first, against mail fetched from a real server. All mail is synthetic.
set -euo pipefail
binary=$(realpath "${1:?prebuilt application}")
root=$(realpath "${2:?private fixture root}")
[[ $DBUS_SESSION_BUS_ADDRESS == "unix:path=$root/runtime/bus" ]]
[[ $XDG_DATA_HOME == "$root/data" ]]
artifacts="$root/meaning-gui"
model=$(realpath "${MAILSTRONAUT_TEST_MODEL_DIR:?explicit pinned local model}")
mkdir -p "$artifacts"
database="$XDG_DATA_HOME/mailstronaut/mail.sqlite3"
imap_user=synthetic-smtp-user
imap_password=SYNTHETIC-SMTP-SECRET-NOT-REAL
# shellcheck source-path=SCRIPTDIR
# shellcheck source=../p04-sync/dovecot.sh
source "$(dirname "${BASH_SOURCE[0]}")/../p04-sync/dovecot.sh"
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
# The deadline is always still ahead, whatever day this runs.
months=(janvier février mars avril mai juin juillet août septembre octobre novembre décembre)
soon="$(date -d '+10 days' +%-d) ${months[$(date -d '+10 days' +%-m) - 1]} $(date -d '+10 days' +%Y)"
message french 'École doctorale' 'Réinscription en école doctorale' "Votre dossier de réinscription doit être déposé avant le $soon."
message italian 'Dipartimento' 'Riunione del dipartimento' 'La riunione è confermata per giovedì a Torino.'
message english 'Finance Office' 'Quarterly budget review' 'Please review the attached budget before Friday.'
message other 'Library' 'Book return' 'Your books are due back next week.'
# Oldest first in the list order, so that the French notice is never first by accident.
touch -d '4 hours ago' "$mail_root/new/french.synthetic"
touch -d '3 hours ago' "$mail_root/new/italian.synthetic"
touch -d '2 hours ago' "$mail_root/new/english.synthetic"
touch -d '1 hour ago' "$mail_root/new/other.synthetic"
dovecot_start
ca=$(realpath crates/mailstronaut-mail/tests/certs/ca.pem)
config="$artifacts/config.nix"
cat > "$config" <<NIX
# Mailstronaut editable configuration
{
  schemaVersion = 1;
  managed = false;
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
portal=''
cleanup() {
  session_cleanup
  dovecot_cleanup
  if [[ -n $portal ]]; then kill "$portal" 2>/dev/null || true; wait "$portal" 2>/dev/null || true; fi
}
trap cleanup EXIT

query() { python3 -c 'import sqlite3,sys; print(sqlite3.connect(sys.argv[1]).execute(sys.argv[2]).fetchone()[0])' "$database" "$1" 2>/dev/null; }
await() {
  local what=$1 expected=$2 sql=$3
  for _ in {1..300}; do
    [[ $(query "$sql" || true) == "$expected" ]] && { printf 'OK: %s\n' "$what"; return 0; }
    kill -0 "$app"; sleep .2
  done
  capture timeout
  printf 'Timed out: %s\n' "$what" >&2; return 1
}
type_query() {
  wtype -M ctrl k -m ctrl -M ctrl a -m ctrl -k BackSpace -s 150
  wtype "$1" -s "${2:-2000}"
}
# Exactly one result: the avatar of a first row and none below it.
shown() {
  for _ in {1..75}; do
    capture waiting
    [[ $(magick "$artifacts/waiting.png" -format '%[fx:(p{250,95}.b<0.995||p{250,95}.r<0.98)&&p{250,185}.r>0.995&&p{250,185}.b>0.995]' info:) == 1 ]] && return 0
    sleep .2
  done
  printf '%s\n' 'No result was shown' >&2; return 1
}
seen() { query 'SELECT count(*) FROM memberships WHERE seen=1'; }
export MAILSTRONAUT_MODEL_DIR=$model CANDLE_NUM_THREADS=1
start initial
await 'all synthetic mail fetched' 4 'SELECT count(*) FROM messages'
await 'word index ready' 0 'SELECT count(*) FROM search_pending'
await 'meaning queue committed' 0 'SELECT count(*) FROM semantic_pending'
await 'the notice with a deadline and the review need attention, the library and the meeting do not' \
  'Quarterly budget review,Réinscription en école doctorale' \
  "SELECT group_concat(subject) FROM (SELECT m.subject FROM analysis a JOIN messages m ON m.id=a.message_id WHERE a.expires_at IS NOT NULL ORDER BY 1)"
[[ $(seen) == 0 ]]
capture attention
# None of these words is in the French notice. Retired queries must leave nothing behind.
type_query 'conference trip' 400
type_query 'grocery delivery' 400
type_query 'reminder about doctoral school re-enrollment' 300
capture looking
shown
capture related
# Passive keyboard selection and model work never mark mail as read.
wtype -k Down -k Up -s 500
[[ $(seen) == 0 ]]
click 350 110
await 'an English query opens the French notice first' 1 "SELECT count(*) FROM memberships s JOIN messages m ON m.id=s.message_id WHERE s.seen=1 AND m.subject='Réinscription en école doctorale'"
[[ $(seen) == 1 ]]
capture related-opened
# Quotes ask for exactly these words, and get nothing else.
type_query '"reminder about doctoral school re-enrollment"' 3000
click 350 110
[[ $(seen) == 1 ]]
capture exact-words-only
# Mail with the words comes before mail that is only about them, misspelt or not.
type_query 'budegt' 3000
capture words-first
click 350 110
await 'word search still finds budget' 1 "SELECT count(*) FROM memberships s JOIN messages m ON m.id=s.message_id WHERE s.seen=1 AND m.subject='Quarterly budget review'"
[[ $(seen) == 2 ]]
wtype -M ctrl , -m ctrl -s 500
click 310 126
wtype 'related' -s 500
capture settings
close_window
# Without its model the application works, and says what is missing.
unset MAILSTRONAUT_MODEL_DIR
start without-model
type_query 'budegt' 2000
click 350 110
capture words-without-model
wtype -M ctrl , -m ctrl -s 500
click 310 126
wtype 'related' -s 500
capture settings-without-model
close_window
printf 'Related mail across languages, exact words, attention and use without a model passed: %s\n' "$artifacts"
