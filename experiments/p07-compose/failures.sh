#!/usr/bin/env bash
# Called only by credentials.sh: a send stopped before anything is submitted, a refused
# sign-in that the outbox retries once accepted, and a send cancelled while in flight.
# Each case uses a fresh profile database. All mail, credentials and servers are synthetic.
set -euo pipefail
binary=$(realpath "${1:?prebuilt application}")
root=$(realpath "${2:?private fixture root}")
fixture=$(realpath "${MAILSTRONAUT_SMTP_FIXTURE:?prebuilt smtp test executable}")
[[ $DBUS_SESSION_BUS_ADDRESS == "unix:path=$root/runtime/bus" ]]
[[ $XDG_DATA_HOME == "$root/data" ]]
artifacts="$root/failures-gui"
mkdir -p "$artifacts"
database="$XDG_DATA_HOME/mailstronaut/mail.sqlite3"
export MAILSTRONAUT_SMTP_PORT_FILE="$artifacts/port"
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
ca=$(realpath crates/mailstronaut-mail/tests/certs/ca.pem)
config="$artifacts/config.nix"
# The argument lists the trusted CA files. An empty list leaves the server's certificate
# unverifiable, which is the untrusted-certificate case.
write_config() {
  cat > "$config" <<NIX
{
  schemaVersion = 1;
  managed = true;
  appearance = "light";
  sync.automatic = false;
  accounts = [{
    id = "${2:-failure-synthetic}";
    provider = "manual";
    address = "sender@example.test";
    displayName = "Synthetic sender";
    userName = "synthetic-smtp-user";
    imap = { host = "imap.example.invalid"; port = 993; security = "tls"; };
    smtp = { host = "localhost"; port = $port; security = "tls"; };
    tls.caFiles = [ $1 ];
    auth = { kind = "password"; secretRef = "failure-password"; };
  }];
}
NIX
}
printf 'SYNTHETIC-SMTP-SECRET-NOT-REAL' | secret-tool store --label='Synthetic failure fixture' \
  application "$(cat assets/app-id)" account failure-synthetic reference failure-password purpose password
# Outbox positions measured from captures of this layout: a failed row's Retry button, and the
# composer's Cancel while a send is in flight.
retry_x=259
retry_y=346
cancel_x=655
cancel_y=811
# The queued row's Cancel after a restart: its row shows Send, then Cancel, under "Waiting to send".
queued_cancel_x=325
queued_cancel_y=234
# shellcheck source-path=SCRIPTDIR
# shellcheck source=../wayland-session.sh
source "$(dirname "${BASH_SOURCE[0]}")/../wayland-session.sh"
server=''
stop_server() {
  if [[ -n "$server" ]]; then kill "$server" 2>/dev/null || true; wait "$server" 2>/dev/null || true; server=''; fi
}
cleanup() {
  session_cleanup
  stop_server
}
trap cleanup EXIT
# The next SMTP behavior, on the port the configuration already names.
serve() {
  stop_server
  rm -f "$MAILSTRONAUT_SMTP_PORT_FILE"
  env "$@" MAILSTRONAUT_SMTP_BIND_PORT="$port" "$fixture" --ignored --exact gui_loopback_server --nocapture \
    >> "$artifacts/server.log" 2>&1 & server=$!
  for _ in {1..100}; do [[ -s $MAILSTRONAUT_SMTP_PORT_FILE ]] && return 0; kill -0 "$server"; sleep .05; done
  return 1
}
# The fixture exits once it has seen one DATA, and keeps what it received.
await_attempt() {
  for _ in {1..150}; do kill -0 "$server" 2>/dev/null || break; kill -0 "$app"; sleep .1; done
  wait "$server"; server=''
}
# Each case creates one outbox row, so the newest row is the one under test.
state() { python3 -c 'import sqlite3,sys; print("%s:%s" % sqlite3.connect(sys.argv[1]).execute("SELECT phase,uncertain FROM outbox ORDER BY rowid DESC LIMIT 1").fetchone())' "$database" 2>/dev/null; }
await_state() {
  for _ in {1..150}; do
    [[ $(state || true) == "$2" ]] && { printf 'OK: %s (%s)\n' "$1" "$2"; return 0; }
    kill -0 "$app"; sleep .2
  done
  printf 'Timed out waiting for: %s (want %s, have %s)\n' "$1" "$2" "$(state || true)" >&2
  return 1
}
compose() {
  wtype -s 200 -M ctrl n -m ctrl -s 700
  wtype -s 100 'to@example.test' -s 100 -M ctrl -M shift b -m shift -m ctrl -s 400
  wtype -s 100 -k Tab -s 100 'blind@example.test' -k Tab -s 100
  wtype 'Synthetic failure · Unicode subject' -k Tab -s 100 'Synthetic body, never submitted.'
  sleep 1
  wtype -s 300 -M ctrl -k Return -m ctrl
}

# Keep this window open as the configuration source changes. The replacement
# account deliberately has no credential and automatic synchronization is off.
reload() { wtype -M ctrl -M shift r -m shift -m ctrl -s 800; }
replace_account() {
  write_config "\"$ca\"" replacement-synthetic
  reload
}
check_replacement_draft() {
  wtype -M ctrl n -m ctrl -s 600 'replacement@example.test'
  for _ in {1..30}; do
    if python3 - "$database" <<'PY'
import json, sqlite3, sys
with sqlite3.connect(sys.argv[1]) as db:
    drafts = db.execute("SELECT content FROM drafts WHERE account_id='replacement-synthetic' AND closed=0")
    sys.exit(0 if any(json.loads(row[0])['to'] == 'replacement@example.test' for row in drafts) else 1)
PY
    then return 0; fi
    sleep .2
  done
  return 1
}

# A server whose certificate cannot be verified: the send stops before any SMTP data.
write_config ''
rm -rf "$XDG_DATA_HOME/mailstronaut"
serve
start untrusted
compose
await_state 'an unverifiable certificate stops the send before any data' failed:0
kill -0 "$server"
printf '%s\n' 'OK: the unverifiable certificate sent no data'
sleep 1
capture untrusted
stop_server

# Hold the store's recovery transaction in flight until the old account has
# been removed. The user's explicit recovery can finish, but its contents must
# not reappear in the editor of the replacement account.
python3 - "$database" "$artifacts" <<'PY' &
import pathlib, sqlite3, sys, time
artifacts = pathlib.Path(sys.argv[2])
with sqlite3.connect(sys.argv[1]) as db:
    db.execute("BEGIN IMMEDIATE")
    (artifacts / "recovery-held").touch()
    for _ in range(80):
        if (artifacts / "release-recovery").exists():
            break
        time.sleep(.05)
    else:
        raise SystemExit("Configuration was not replaced during the recovery")
PY
holder=$!
for _ in {1..30}; do [[ -f $artifacts/recovery-held ]] && break; sleep .05; done
[[ -f $artifacts/recovery-held ]]
click 362 327
replace_account
touch "$artifacts/release-recovery"
wait "$holder"
await_state 'selected draft recovery committed for its original account' cancelled:0
sleep .5
printf 'replacement clipboard' | wl-copy
wtype -M ctrl a c -m ctrl -s 200
[[ $(wl-paste --no-newline) == 'replacement clipboard' ]]
check_replacement_draft
capture reload-recovered-draft
printf '%s\n' 'OK: the recovered draft stayed out of the replacement editor'
close_window

# A refused sign-in stops the send before any data. Once the server accepts the sign-in,
# Retry in the outbox sends the same message, and the refusal is not a duplicate warning.
write_config "\"$ca\""
rm -rf "$XDG_DATA_HOME/mailstronaut"
serve MAILSTRONAUT_SMTP_REJECT_AUTH=1
start signin
compose
await_state 'a refused sign-in stops the send before any data' failed:0
kill -0 "$server"
printf '%s\n' 'OK: the refused sign-in sent no data'
sleep 1
capture signin-refused
stop_server
serve
click "$retry_x" "$retry_y"
await_attempt
await_state 'retrying after the sign-in is accepted' accepted:0
sleep 1
capture signin-retried
close_window

# A send cancelled while in flight submits nothing and leaves the draft restored.
write_config "\"$ca\""
rm -rf "$XDG_DATA_HOME/mailstronaut"
serve MAILSTRONAUT_SMTP_STALL=1
start cancel
compose
sleep 3
capture cancel-sending
click "$cancel_x" "$cancel_y"
sleep 2
await_state 'cancelling an in-flight send leaves it cancelled' cancelled:0
kill -0 "$server"
printf '%s\n' 'OK: the cancelled send submitted nothing'
sleep 1
capture cancelled
stop_server
close_window

# An invalid edit keeps the same in-flight Send. Adopting another account while
# SMTP is paused before its greeting cancels the old attempt and restores the draft.
write_config "\"$ca\""
rm -rf "$XDG_DATA_HOME/mailstronaut"
serve MAILSTRONAUT_SMTP_STALL=1
start reload-send
compose
await_state 'old account send is waiting for SMTP' pending:0
printf '{ broken' > "$config"
reload
[[ $(state) == pending:0 ]]
replace_account
await_state 'account replacement cancels the original send' cancelled:0
kill -0 "$server"
check_replacement_draft
capture reload-send-replacement
close_window
stop_server

# Exercise Retry separately; its outbox row already exists from a refused login.
write_config "\"$ca\""
rm -rf "$XDG_DATA_HOME/mailstronaut"
serve MAILSTRONAUT_SMTP_REJECT_AUTH=1
start reload-retry
compose
await_state 'original login is refused before Retry' failed:0
stop_server
serve MAILSTRONAUT_SMTP_STALL=1
click "$retry_x" "$retry_y"
await_state 'Retry reaches a pending SMTP attempt' pending:0
replace_account
await_state 'account replacement cancels the outbox retry' cancelled:0
kill -0 "$server"
check_replacement_draft
capture reload-retry-replacement
close_window
stop_server

# A send stopped in its pre-flight check is still queued after a crash. Restarting neither sends
# it nor contacts the server, and its Cancel leaves it cancelled.
write_config "\"$ca\""
rm -rf "$XDG_DATA_HOME/mailstronaut"
serve MAILSTRONAUT_SMTP_STALL=1
start queued
compose
sleep 3
kill -KILL "$app"
wait "$app" 2>/dev/null || true
app=''
[[ $(state) == pending:0 ]]
printf '%s\n' 'OK: a send stopped before submission is still queued after a crash'
stop_server
serve
start queued-restarted
wtype -s 200 -M ctrl 2 -m ctrl -s 900
sleep 5
kill -0 "$server"
[[ $(state) == pending:0 ]]
printf '%s\n' 'OK: restarting neither sent the queued message nor contacted the server'
sleep 1
capture queued-restarted
click "$queued_cancel_x" "$queued_cancel_y"
sleep 2
await_state 'cancelling the restarted queued message leaves it cancelled' cancelled:0
kill -0 "$server"
printf '%s\n' 'OK: the cancelled queued message submitted nothing'
sleep 1
capture queued-cancelled
stop_server
close_window

if grep -l 'SYNTHETIC-SMTP-SECRET-NOT-REAL' "$artifacts"/*.log > /dev/null; then
  printf '%s\n' 'Synthetic credential appeared in a log' >&2; exit 1
fi
if grep -Eil 'panicked at|fatal error' "$artifacts"/*-app.log > /dev/null; then
  printf '%s\n' 'Application reported a runtime failure' >&2; exit 1
fi
printf 'Send failure acceptance: %s\n' "$artifacts"
