#!/usr/bin/env bash
# A prebuilt test-only GPUI lifecycle probe in an isolated native Wayland session.
set -euo pipefail
: "${APP_TESTS:?run through checks/run.sh}"
root=$(realpath "${2:?private fixture root}")
touch "$root/synthetic-lifecycle"
export MAILSTRONAUT_LIFECYCLE_ROOT="$root"
binary="$root/fixture-runner"
cat > "$binary" <<'RUNNER'
#!/usr/bin/env bash
exec "$APP_TESTS" lifecycle_tests::native_headless_attach_close_detach_reopen --exact --ignored --nocapture
RUNNER
chmod 700 "$binary"
config="$root/unused.nix" artifacts="$root"
cleanup() { session_cleanup; }
trap cleanup EXIT
# shellcheck source-path=SCRIPTDIR
# shellcheck source=../wayland-session.sh
source "$(dirname "${BASH_SOURCE[0]}")/../wayland-session.sh"
wait_for() {
  for _ in {1..200}; do [[ -f $root/$1 ]] && return 0; kill -0 "$app"; sleep .05; done
  printf 'Lifecycle did not reach %s: %s\n' "$1" "$root" >&2; return 1
}
start first
wait_for attached-1
capture first-window
swaymsg -t get_tree > "$root/first-tree.json"
swaymsg '[app_id="io.github.eduardz1.Mailstronaut"] kill' > /dev/null
wait_for headless-1
kill -0 "$app"
if window_open; then printf '%s\n' 'A hidden window survived detachment.' >&2; exit 1; fi
wait_for heartbeat
before=$(cat "$root/heartbeat")
sleep .2
after=$(cat "$root/heartbeat")
(( after > before ))
touch "$root/reopen"
wait_for attached-2
for _ in {1..100}; do window_open && break; kill -0 "$app"; sleep .05; done
window_open
capture second-window
swaymsg -t get_tree > "$root/second-tree.json"
python3 - "$root" "$app" <<'PYWINDOWS'
import json,sys
from pathlib import Path
root=Path(sys.argv[1]); pid=int(sys.argv[2])
def windows(n):
    found=[n] if n.get('app_id')=='io.github.eduardz1.Mailstronaut' else []
    return found+sum((windows(c) for c in n.get('nodes',[])+n.get('floating_nodes',[])),[])
first=windows(json.loads((root/'first-tree.json').read_text()))
second=windows(json.loads((root/'second-tree.json').read_text()))
assert len(first)==len(second)==1
assert first[0]['pid']==second[0]['pid']==pid
assert first[0]['id']!=second[0]['id']
print('Two distinct compositor windows belong to the same retained process.',flush=True)
PYWINDOWS
swaymsg '[app_id="io.github.eduardz1.Mailstronaut"] kill' > /dev/null
wait_for passed
wait "$app"; app=''
printf 'Native headless attach/detach feasibility passed: %s\n' "$root"
