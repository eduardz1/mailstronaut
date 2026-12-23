#!/usr/bin/env bash
# Try the installed Flatpak: its commands, then checks from checks/ inside the sandbox. Run
# build-and-install.sh first, then: bash flatpak/check.sh [CHECK...]
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
installed() {
  nix develop .#flatpak --command bash flatpak/isolated.sh flatpak run --unshare=network --filesystem="$PWD/examples:ro" \
    io.github.eduardz1.Mailstronaut "$@"
}
installed --version
installed config check --path "$PWD/examples/config.nix"
(($#)) || set -- package/{portals,sandbox} accounts/{adding,oauth} background/reopening mailbox/reading reader/files settings/settings reminders/choose \
  accessibility/names
APP=flatpak/in-sandbox.sh bash checks/run.sh "$@"
