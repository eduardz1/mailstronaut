#!/usr/bin/env bash
# Called only by credentials.sh: archiving in an account without an Archive folder creates one
# on the server, but only after the Undo window. All mail is synthetic, on a private Dovecot.
set -euo pipefail
binary=$(realpath "${1:?prebuilt application}")
root=$(realpath "${2:?private fixture root}")
[[ $DBUS_SESSION_BUS_ADDRESS == "unix:path=$root/runtime/bus" ]]
[[ $XDG_DATA_HOME == "$root/data" ]]
artifacts="$root/archive-gui"
mkdir -p "$artifacts"
database="$XDG_DATA_HOME/mailstronaut/mail.sqlite3"
imap_user=synthetic-smtp-user
imap_password=SYNTHETIC-SMTP-SECRET-NOT-REAL
# shellcheck disable=SC2034 # read by dovecot.sh
dovecot_without_archive=1
# shellcheck source-path=SCRIPTDIR
# shellcheck source=dovecot.sh
source "$(dirname "${BASH_SOURCE[0]}")/dovecot.sh"
seed_message archived <<'MAIL'
From: Correspondent <correspondent@example.test>
To: reader@example.test
Subject: Synthetic message to archive
Message-ID: <archived@example.test>
Date: Mon, 02 Nov 2026 10:00:00 +0000
Content-Type: text/plain; charset=utf-8

Synthetic body marker-archived.
MAIL
ca=$(realpath crates/mailstronaut-mail/tests/certs/ca.pem)
config="$artifacts/config.nix"
cat > "$config" <<NIX
{
  schemaVersion = 1;
  managed = true;
  appearance = "light";
  sync.pollSeconds = 3600;
  accounts = [{
    id = "archive-synthetic";
    provider = "manual";
    address = "reader@example.test";
    displayName = "Synthetic reader";
    userName = "$imap_user";
    imap = { host = "localhost"; port = $imap_port; security = "tls"; };
    smtp = { host = "imap.example.invalid"; port = 465; security = "tls"; };
    tls.caFiles = [ "$ca" ];
    auth = { kind = "password"; secretRef = "archive-password"; };
  }];
}
NIX
printf '%s' "$imap_password" | secret-tool store --label='Synthetic archive fixture' \
  application "$(cat assets/app-id)" account archive-synthetic reference archive-password purpose password
# shellcheck source-path=SCRIPTDIR
# shellcheck source=../wayland-session.sh
source "$(dirname "${BASH_SOURCE[0]}")/../wayland-session.sh"
trap 'session_cleanup; dovecot_cleanup' EXIT
query() { python3 -c 'import sqlite3,sys; print(sqlite3.connect(sys.argv[1]).execute(sys.argv[2]).fetchone()[0])' "$database" "$1" 2>/dev/null; }
await() {
  local what=$1 expected=$2 sql=$3
  for _ in {1..150}; do
    [[ $(query "$sql" || true) == "$expected" ]] && { printf 'OK: %s\n' "$what"; return 0; }
    kill -0 "$app"; sleep .2
  done
  printf 'Timed out waiting for: %s (last value %s)\n' "$what" "$(query "$sql" || true)" >&2
  return 1
}

dovecot_start
start archive
await 'the message reached the cache' 1 "SELECT count(*) FROM messages"
await 'the account has no Archive folder' 0 "SELECT count(*) FROM folders WHERE role='archive'"
wtype -s 200 -M ctrl l -m ctrl -s 300 -k Down -s 300 -k Return -s 900
wtype -M alt e -m alt -s 700
await 'archiving hides the message at once' 1 "SELECT count(*) FROM pending_moves WHERE destination='' AND state='pending'"
[[ ! -e $mail_root/.Archive ]]
printf '%s\n' 'OK: no folder is created within the Undo window'
capture archive-undo
await 'the new Archive folder holds the message' 1 "SELECT count(*) FROM memberships s JOIN folders f ON f.id=s.folder_id WHERE f.role='archive' AND f.name='Archive'"
server_flags Archive marker-archived > /dev/null
if server_flags INBOX marker-archived > /dev/null; then exit 1; fi
grep -qx 'Archive' "$mail_root/subscriptions"
[[ $(query "SELECT count(*) FROM pending_moves") == 0 ]]
printf '%s\n' 'OK: the server moved the message, and lists the folder for other programs'
sleep 1
capture archive-created
close_window

if grep -Eil 'panicked at|fatal error' "$artifacts"/*-app.log > /dev/null; then
  printf '%s\n' 'Application reported a runtime failure' >&2; exit 1
fi
printf 'Archive acceptance: %s\n' "$artifacts"
