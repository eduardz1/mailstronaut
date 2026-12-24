#!/usr/bin/env bash
# Uses the application in a window with 2,000 made-up messages, and fails if anything takes more
# work than crates/mailstronaut/src/workspace/speed/limits.rs allows. docs/DELIVERY.md says more.
set -euo pipefail
binary=$(realpath "${APP_TESTS:?the compiled tests of the application}")
artifacts=$(realpath "${MAILSTRONAUT_SECRET_TEST_ROOT:?run through checks/private-session.sh}")
config="$artifacts/none"
# With somebody to read the screen aloud, GPUI draws everything in each frame.
unset MAILSTRONAUT_ATSPI_LIBEXEC
trap session_cleanup EXIT
# shellcheck source-path=SCRIPTDIR
# shellcheck source=wayland-session.sh
source "$(dirname "${BASH_SOURCE[0]}")/wayland-session.sh"
wtype -k Escape -s 600000 > "$artifacts/keyboard.log" 2>&1 & keyboard=$!
sleep .3
mkdir "$artifacts/mail"
MAILSTRONAUT_SPEED_ROOT="$artifacts/mail" timeout 600 "$binary" --exact --ignored --nocapture \
  workspace::speed::nothing_costs_more_than_it_may
