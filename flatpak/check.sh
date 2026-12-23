#!/usr/bin/env bash
# Run on CI with: nix develop .#gui-test --command bash flatpak/check.sh
# Requires the current app to have been built by build-and-install.sh first.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
mkdir -p target/flatpak
export FLATPAK_SYSTEM_DIR="$PWD/target/flatpak-sdk/system"
export MAILSTRONAUT_FLATPAK_USER_DIR="$PWD/target/flatpak-sdk/installation"
bash flatpak/isolated.sh flatpak run --command=mailstronaut \
  --unshare=network io.github.eduardz1.Mailstronaut --version
bash flatpak/isolated.sh flatpak run --command=mailstronaut \
  --unshare=network --filesystem="$PWD/examples:ro" io.github.eduardz1.Mailstronaut \
  config check --path "$PWD/examples/config.nix"
# The compiled tests play the desktop in these. They come from the ordinary shell.
nix develop --command cargo test --workspace --all-features --locked --offline --no-run \
  --message-format=json > target/flatpak/programs.json
program() {
  python3 - "$1" <<'PY'
import json, sys
found = {item['executable'] for item in map(json.loads, open('target/flatpak/programs.json'))
         if item.get('reason') == 'compiler-artifact' and item.get('executable')
         and item['profile']['test'] and item['target']['name'] == sys.argv[1]}
assert len(found) == 1, (sys.argv[1], found)
print(found.pop())
PY
}
APP_TESTS=$(program mailstronaut) KEYRING_TESTS=$(program flatpak_keyring)
export APP_TESTS KEYRING_TESTS
for check in gui-smoke portal-reach attach-smoke; do
  # shellcheck disable=SC2016
  bash checks/private-session.sh bash -c 'exec bash "flatpak/$1.sh" installed "$MAILSTRONAUT_SECRET_TEST_ROOT"' - "$check"
  printf 'OK: %s\n' "$check"
done
