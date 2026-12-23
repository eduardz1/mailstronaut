#!/usr/bin/env bash
# An everyday-use session: two synthetic accounts on a real local IMAP server, a private
# keyring and a headless compositor. It stays up until `stop` appears, so that a person or
# an agent can use the app through `drive.sh`. Start it with
# `bash checks/run.sh daily/session`; see drive.sh for the commands. With a Python script as the
# third argument, it runs that in place of the wait: this is how the checks in *.py are run.
set -euo pipefail
binary=$(realpath "${1:?prebuilt application}")
root=$(realpath "${2:?private fixture root}")
script=${3:-}
[[ $DBUS_SESSION_BUS_ADDRESS == "unix:path=$root/runtime/bus" ]]
artifacts="$root/daily"
mkdir -p "$artifacts"
imap_user=work
imap_password=SYNTHETIC-DAILY-SECRET-NOT-REAL
# shellcheck source-path=SCRIPTDIR
# shellcheck source=../sync/dovecot.sh
source "$(dirname "${BASH_SOURCE[0]}")/../sync/dovecot.sh"
cleanup() {
  if declare -F session_cleanup > /dev/null; then session_cleanup; fi
  for pid in "$smtp_pid" "$registry" "$launcher"; do
    if [[ -n $pid ]]; then kill "$pid" 2> /dev/null || true; fi
  done
  dovecot_cleanup
}
smtp_pid='' registry='' launcher=''
trap cleanup EXIT
printf 'home:{PLAIN}%s\n' "$imap_password" >> "$dovecot_root/passwd"
python3 "$(dirname "${BASH_SOURCE[0]}")/corpus.py" "$dovecot_root/mail" "${MAILSTRONAUT_DAILY_BULK:-60}"
dovecot_start
certificates=$(realpath crates/mailstronaut-mail/tests/certs)
python3 "$(dirname "${BASH_SOURCE[0]}")/smtp.py" "$certificates/localhost.pem" "$certificates/localhost-key.pem" \
  "$dovecot_root/mail" "$artifacts/outgoing" "$artifacts/smtp-port" > "$artifacts/smtp.log" 2>&1 &
smtp_pid=$!
for _ in {1..100}; do [[ -s $artifacts/smtp-port ]] && break; sleep .05; done
smtp_port=$(< "$artifacts/smtp-port")
ca=$(realpath crates/mailstronaut-mail/tests/certs/ca.pem)
config="$artifacts/config.nix"
cat > "$config" <<NIX
# Mailstronaut editable configuration
{
  schemaVersion = 1; managed = false; appearance = "${MAILSTRONAUT_DAILY_APPEARANCE:-light}";
  timeZone = "Europe/Paris";
  priority.enabled = true;
  accounts = map (id: {
    inherit id; provider = "manual"; address = "\${id}@example.test";
    displayName = "Robin Reader"; userName = id;
    imap = { host = "localhost"; port = $imap_port; security = "tls"; };
    smtp = { host = "localhost"; port = $smtp_port; security = "tls"; };
    tls.caFiles = [ "$ca" ]; auth = { kind = "password"; secretRef = id; };
  }) [ "work" "home" ];
}
NIX
for account in work home; do
  printf '%s' "$imap_password" | secret-tool store --label='Synthetic daily fixture' \
    application "$(cat assets/app-id)" account "$account" reference "$account" purpose password
done
# Real fonts, as on a desktop.
unset FONTCONFIG_FILE
# shellcheck source-path=SCRIPTDIR
# shellcheck source=../wayland-session.sh
source "$(dirname "${BASH_SOURCE[0]}")/../wayland-session.sh"
swaymsg output HEADLESS-1 mode "${MAILSTRONAUT_DAILY_MODE:-1440x900}" scale "${MAILSTRONAUT_DAILY_SCALE:-1}" > /dev/null
if [[ -n $script ]]; then
  # What a screen reader talks to. Its settings are kept in memory, away from anybody's own.
  export GSETTINGS_BACKEND=memory
  "$MAILSTRONAUT_ATSPI_LIBEXEC/at-spi-bus-launcher" --launch-immediately > "$artifacts/launcher.log" 2>&1 & launcher=$!
  gdbus wait --session --timeout 10 org.a11y.Bus
  export artifacts config mail_root dovecot_root APP="$binary"
  A11Y_ADDRESS=$(gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress)
  A11Y_ADDRESS=${A11Y_ADDRESS#*\'} A11Y_ADDRESS=${A11Y_ADDRESS%\'*}
  export A11Y_ADDRESS
  AT_SPI_BUS_ADDRESS="$A11Y_ADDRESS" "$MAILSTRONAUT_ATSPI_LIBEXEC/at-spi2-registryd" --use-gnome-session > "$artifacts/registry.log" 2>&1 & registry=$!
  PYTHONPATH="$PWD/checks:$PYTHONPATH" python3 -B "$script" "${@:4}"
  exit
fi
start daily
{
  for name in WAYLAND_DISPLAY SWAYSOCK XDG_RUNTIME_DIR XDG_DATA_HOME DBUS_SESSION_BUS_ADDRESS artifacts app mail_root dovecot_root; do
    printf 'export %s=%q\n' "$name" "${!name}"
  done
} > "$artifacts/session.env"
ln -sfn "$artifacts" target/daily
printf 'Everyday session ready: %s\n' "$artifacts"
while [[ ! -e $artifacts/stop ]] && kill -0 "$app" 2> /dev/null; do sleep .2; done
