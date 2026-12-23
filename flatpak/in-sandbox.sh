#!/usr/bin/env bash
# The installed Flatpak, as the program that a check in checks/ starts:
#   APP=flatpak/in-sandbox.sh bash checks/run.sh reader/files
# It gets the permissions of the manifest, and the folder of the check.
set -euo pipefail
root=${MAILSTRONAUT_SECRET_TEST_ROOT:?run through checks/run.sh}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
# Flatpak decides where the application keeps its files. The check finds them in its own folders.
kept=$HOME/.var/app/io.github.eduardz1.Mailstronaut
for pair in "data $XDG_DATA_HOME" "config $XDG_CONFIG_HOME" "cache $XDG_CACHE_HOME" ".local/state $XDG_STATE_HOME"; do
  (umask 077 && mkdir -p "$kept/${pair%% *}/mailstronaut")
  [[ -e ${pair#* }/mailstronaut ]] || ln -s "$kept/${pair%% *}/mailstronaut" "${pair#* }/mailstronaut"
done
# The passwords of the made-up accounts, in the keyring that only the sandbox reads.
keyring=$kept/data/keyrings/default.keyring
if [[ -e $root/portal/portal-secret && ! -e $keyring ]]; then
  MAILSTRONAUT_SEED_KEYRING=$keyring MAILSTRONAUT_SEED_SECRET=$root/portal/portal-secret \
    "$KEYRING_TESTS" --ignored --exact seed_portal_keyring
fi
# The path of a socket can only be 108 bytes long, and Flatpak makes some in deep folders. A real
# runtime folder has one name inside and outside; this one has to be shown to the sandbox.
if [[ ! -L $XDG_RUNTIME_DIR/flatpak ]]; then
  ln -s "${MAILSTRONAUT_SANDBOX_RUNTIME:-$(mktemp -d /tmp/mailstronaut.XXXXXX)}" "$XDG_RUNTIME_DIR/flatpak"
fi
short=$(readlink "$XDG_RUNTIME_DIR/flatpak")
export FLATPAK_USER_DIR=$here/target/flatpak-sdk/installation FLATPAK_SYSTEM_DIR=$here/target/flatpak-sdk/system
XDG_RUNTIME_DIR=$short flatpak run --command=mailstronaut --filesystem="$root" \
  --filesystem="$short" --filesystem="$here/crates/mailstronaut-mail/tests/certs:ro" io.github.eduardz1.Mailstronaut "$@"
