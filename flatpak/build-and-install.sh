#!/usr/bin/env bash
# Build the Flatpak without network, then install it into the private installation of
# `isolated.sh`. Run from the repository root: nix develop .#flatpak --command bash flatpak/build-and-install.sh
set -euo pipefail
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"
builder_options=()
if [[ ${MAILSTRONAUT_FLATPAK_DISABLE_ROFILES_FUSE:-0} == 1 ]]; then
  builder_options+=(--disable-rofiles-fuse)
fi
# One full build at a time. The build machine has a lock which all checkouts share.
gate_lock_path=/builds/.mailstronaut-nix-gate.lock
[[ -d /builds ]] || gate_lock_path=target/package-gate.lock
exec {gate_lock}>"$gate_lock_path"
if ! flock --nonblock "$gate_lock"; then
  printf '%s\n' 'Another coordinated package build is already running.' >&2
  exit 73
fi
mkdir -p target/flatpak
printf 'running\n' > target/flatpak-build.status
result=0
if { bash flatpak/prepare.sh &&
  bash flatpak/isolated.sh bash flatpak/preflight.sh;
} > target/flatpak-build.log 2>&1; then
  {
    bash flatpak/isolated.sh flatpak-builder --force-clean --disable-download "${builder_options[@]}" \
      --state-dir=target/flatpak/state --repo=target/flatpak/repo \
      target/flatpak/build flatpak/io.github.eduardz1.Mailstronaut.json &&
    # Preflight verified the installed runtime. Deploy only the app from the local repo.
    bash flatpak/isolated.sh flatpak install --user --or-update --no-deps --no-related \
      --noninteractive --app "$root/target/flatpak/repo" io.github.eduardz1.Mailstronaut
  } >> target/flatpak-build.log 2>&1 || result=$?
else
  result=$?
fi
printf '%s\n' "$result" > target/flatpak-build.status.tmp
mv target/flatpak-build.status.tmp target/flatpak-build.status
printf 'Flatpak build exited %s; log: %s/target/flatpak-build.log\n' "$result" "$root"
exit "$result"
