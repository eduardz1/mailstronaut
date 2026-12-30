#!/usr/bin/env bash
# Run checks which use the application as a person does: in a window on a private desktop, with
# made-up mail on private servers. Nothing of yours is read or changed.
#   bash checks/run.sh                          all of them
#   bash checks/run.sh sync/idle compose/gui    only these
# A check leaves its log and pictures in target/checks/NAME. CHECKS_AT_ONCE says how many run
# side by side, APP which program is checked.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

checks=(
  window bus speed accounts/{adding,keyring,oauth,reload} accessibility/names background/{gui,instance,lifecycle,reopening,sync}
  compose/{actions:full,actions:no-move,actions:neither,attachments,delivery,discard,failures,forward,gui,identity,modes,safe,sent-copy}
  mailbox/{aim,backlog,parts,reading,recovery,tiles} package/{portals,sandbox}
  priority/gui reminders/choose settings/{keyboard,motion,settings,themes} reader/{files,hostile,meeting,page,privacy,speed,unsubscribe} search/{filters,gui}
  sync/{archive,faults,folders,sorting,gui,history,idle,step,multi-progress,notify:private,notify:preview,notify:disabled,older}
)
# These also need the model, and the second a program built for speed.
if [[ -n ${MAILSTRONAUT_TEST_MODEL_DIR:-} ]]; then checks+=(search/older); fi
if [[ -n ${MAILSTRONAUT_TEST_MODEL_DIR:-} && -n ${APP:-} ]]; then checks+=(search/meaning); fi

if [[ -z ${CHECKS_READY:-} ]]; then
  # The programs come from the ordinary shell: the other one would compile everything again.
  mkdir -p target/checks
  nix develop --command bash -c 'cargo build --offline --locked --quiet &&
    cargo test --workspace --all-features --offline --locked --no-run --message-format=json --quiet' > target/checks/programs.json
  CHECKS_READY=1 exec nix develop .#gui-test --command bash checks/run.sh "$@"
fi

program() {
  python3 - "$1" <<'PY'
import json, sys
found = {item['executable'] for item in map(json.loads, open('target/checks/programs.json'))
         if item.get('reason') == 'compiler-artifact' and item.get('executable')
         and item['profile']['test'] and item['target']['name'] == sys.argv[1]}
assert len(found) == 1, (sys.argv[1], found)
print(found.pop())
PY
}
APP=$(realpath "${APP:-target/debug/mailstronaut}")
APP_TESTS=$(program mailstronaut) CREDENTIAL_TESTS=$(program credentials)
SMTP_TESTS=$(program smtp) RENDER_TESTS=$(program mailstronaut_render)
KEYRING_TESTS=$(program flatpak_keyring)
export APP APP_TESTS CREDENTIAL_TESTS SMTP_TESTS RENDER_TESTS KEYRING_TESTS

one() {
  local name=$1 script=checks/${1%%:*}.sh variant='' log
  [[ $name == *:* ]] && variant=${name#*:}
  log=target/checks/${name//[\/:]/-}.log
  local began=$SECONDS result=ok
  # A check in Python finds everything the everyday session has, and the application not yet started.
  if [[ -e ${script%.sh}.py ]]; then variant=${script%.sh}.py script=checks/daily/session.sh; fi
  # shellcheck disable=SC2016
  bash checks/private-session.sh bash -c 'exec bash "$1" "$APP" "$MAILSTRONAUT_SECRET_TEST_ROOT" ${2:+"$2"}' - \
    "$script" "$variant" > "$log" 2>&1 || result=FAILED
  printf '%-6s %4ss  %s%s\n' "$result" "$((SECONDS - began))" "$name" "$([[ $result == ok ]] || printf '  (%s)' "$log")"
  [[ $result == ok ]]
}
export -f one
(($#)) || set -- "${checks[@]}"
printf '%s\0' "$@" | xargs -0 -P "${CHECKS_AT_ONCE:-4}" -I{} bash -c 'one {}'
