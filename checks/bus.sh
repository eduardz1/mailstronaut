#!/usr/bin/env bash
# The tests of the application which need a session bus: one instance at a time, opening links,
# and reminders as notifications. The desktop they talk to is part of the tests.
set -euo pipefail
root=$(realpath "${MAILSTRONAUT_SECRET_TEST_ROOT:?run through checks/private-session.sh}")
tests=$(realpath "${APP_TESTS:?the compiled tests of the application}")
touch "$root/synthetic-instance" "$root/synthetic-link-portal"
export MAILSTRONAUT_INSTANCE_ROOT="$root" MAILSTRONAUT_LINK_PORTAL_ROOT="$root" MAILSTRONAUT_REMINDER_TEST_ROOT="$root"
for test in \
  instance::tests::private_ownership_activation_conflicts_shutdown_and_timeout \
  link_portal::tests::handoff_is_explicit_bounded_cancellable_and_redacted \
  reminders::portal_tests::private_portal_reminders_replace_after_crash_and_honor_actions_privacy_and_mute; do
  timeout 60 "$tests" "$test" --exact --ignored --nocapture
done
