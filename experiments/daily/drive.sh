#!/usr/bin/env bash
# Use the running everyday session: bash experiments/daily/drive.sh 'click 200 300; shot inbox'
# Commands: shot NAME, click X Y, with MODIFIER X Y (a click while it is held), wheel X Y STEPS, move X Y, key WTYPE-ARGS, type TEXT,
# film NAME FRAMES (consecutive captures), quit.
set -euo pipefail
# shellcheck source=/dev/null
source target/daily/session.env
: "${artifacts:?}"
shot() { timeout 15 grim "$artifacts/$1.png"; }
film() { for ((frame = 0; frame < $2; frame++)); do timeout 15 grim -t ppm "$artifacts/$1-$(printf '%03d' "$frame").ppm"; done; }
move() { swaymsg seat seat0 cursor set "$1" "$2" > /dev/null; sleep .1; }
click() {
  move "$1" "$2"
  swaymsg seat seat0 cursor press button1 > /dev/null
  swaymsg seat seat0 cursor release button1 > /dev/null
  sleep .4
}
with() {
  wtype -M "$1" -s 700 -m "$1" &
  sleep .15
  click "$2" "$3"
  wait
}
# Sway's own button4/button5 presses only amount to 1/120 of a notch.
wheel() {
  move "$1" "$2"
  local distance=15 count=$3
  if ((count < 0)); then distance=-15 count=$((-count)); fi
  for ((step = 0; step < count; step++)); do
    wlrctl pointer scroll "$distance" 0
    sleep .03
  done
}
# A modifier left held would turn the next click into a different one.
key() {
  local release=() previous=
  for word in "$@"; do
    if [[ $previous == -M ]]; then release+=(-m "$word"); fi
    previous=$word
  done
  wtype "$@" "${release[@]}"
  sleep .3
}
type() { wtype -d 8 -- "$1"; sleep .3; }
quit() { touch "$artifacts/stop"; }
eval "$1"
