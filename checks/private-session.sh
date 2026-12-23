#!/usr/bin/env bash
# Run a command with a profile, a session bus and an unlocked keyring of its own:
#   bash checks/private-session.sh COMMAND [ARGUMENT...]
# The command finds the folder of all this in MAILSTRONAUT_SECRET_TEST_ROOT. Your own session, mail
# and keyring are never reached: there is nothing on the new bus which could start another service.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
mkdir -p target
# A short name, as the path of a socket can only be 108 bytes long.
root=$(realpath "$(mktemp -d "$PWD/target/acc.XXXXXX")")
export MAILSTRONAUT_SECRET_TEST_ROOT="$root" HOME="$root/home"
export XDG_DATA_HOME="$root/data" XDG_CONFIG_HOME="$root/config" XDG_STATE_HOME="$root/state"
export XDG_CACHE_HOME="$root/cache" XDG_RUNTIME_DIR="$root/runtime"
mkdir -p "$HOME" "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$XDG_RUNTIME_DIR"
chmod 700 "$root" "$XDG_RUNTIME_DIR"
unset DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET SWAYSOCK
bus='' keyring=''
cleanup() {
  # The short folder that flatpak/in-sandbox.sh had to make elsewhere.
  if [[ -L $XDG_RUNTIME_DIR/flatpak ]]; then rm -rf -- "$(readlink "$XDG_RUNTIME_DIR/flatpak")"; fi
  for pid in "$keyring" "$bus"; do
    if [[ -n $pid ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
  done
}
trap cleanup EXIT
cat > "$root/bus.conf" <<CONFIG
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=$root/runtime/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/><allow own="*"/>
    <allow send_destination="*"/><allow receive_sender="*"/>
  </policy>
</busconfig>
CONFIG
dbus-daemon --nofork --nopidfile --config-file="$root/bus.conf" > "$root/bus.log" 2>&1 & bus=$!
export DBUS_SESSION_BUS_ADDRESS="unix:path=$root/runtime/bus"
for _ in {1..100}; do [[ -S $root/runtime/bus ]] && break; kill -0 "$bus"; sleep .05; done
# The password protects nothing: this keyring only ever holds made-up passwords.
printf '%s' 'mailstronaut-synthetic-fixture-only' | gnome-keyring-daemon --foreground --unlock \
  --components=secrets --control-directory="$root/runtime/control" > "$root/keyring.log" 2>&1 & keyring=$!
printf '%s\n' "$bus" > "$root/bus.pid"
printf '%s\n' "$keyring" > "$root/keyring.pid"
for _ in {1..100}; do
  dbus-send --session --dest=org.freedesktop.secrets --type=method_call --print-reply \
    /org/freedesktop/secrets org.freedesktop.DBus.Peer.Ping > /dev/null 2>&1 && break
  sleep .05
done
"$@"
