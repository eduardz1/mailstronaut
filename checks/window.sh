#!/usr/bin/env bash
# Run through nix develop .#gui-test, against a prebuilt current application.
set -euo pipefail
binary=$(realpath "${1:?prebuilt application}")
root=$(realpath "${2:?private fixture root}")
export VK_DRIVER_FILES="${MAILSTRONAUT_TEST_VULKAN_ICD:?pinned software Vulkan driver}"
export XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=sway
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
compositor='' app='' keyboard=''
cleanup() {
  for pid in "$app" "$keyboard" "$compositor"; do
    if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
  done
}
trap cleanup EXIT
if DISPLAY=:9876 "$binary" --demo > "$root/no-wayland.log" 2>&1; then
  printf '%s\n' 'Application incorrectly accepted an X11-only session' >&2
  exit 1
fi
grep -q 'requires a native Wayland session' "$root/no-wayland.log"
export WAYLAND_DISPLAY=mailstronaut-test
# A standard headless compositor supplies the seat GPUI requires. XWayland is disabled.
cat > "$root/sway.conf" <<'SWAY'
xwayland disable
output HEADLESS-1 mode 1280x840
seat seat0 fallback true
default_border none
SWAY
WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
  sway --unsupported-gpu --config "$root/sway.conf" > "$root/compositor.log" 2>&1 & compositor=$!
for _ in {1..200}; do
  socket=$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -type s -name 'wayland-*' -print -quit)
  [[ -n "$socket" ]] && break
  kill -0 "$compositor"; sleep .05
done
[[ -S $socket ]]
export WAYLAND_DISPLAY="$socket"
# Retain the seat's keyboard capability before GPUI binds its input objects,
# matching the other native harnesses. One-shot devices can lose the first binding.
wtype -k Escape -s 300000 > "$root/keyboard.log" 2>&1 & keyboard=$!
sleep .3
WAYLAND_DEBUG=client "$binary" --demo > "$root/client.log" 2>&1 & app=$!
for _ in {1..300}; do
  grep -q 'wl_surface.*commit' "$root/client.log" && break
  kill -0 "$app"; sleep .1
done
grep -q 'xdg_toplevel.*set_app_id.*io.github.eduardz1.Mailstronaut' "$root/client.log"
grep -q 'wl_surface.*commit' "$root/client.log"
# Allow the off-thread HTML fixture and subsequent frame to finish.
sleep 3
kill -0 "$app"
timeout 15 grim "$root/window.png" > "$root/capture.log" 2>&1
[[ -s $root/window.png ]]
# Keep the virtual keyboard alive while GPUI binds its seat and input objects.
wtype -s 400 -M ctrl -M shift d -m shift -m ctrl -s 2000
timeout 15 grim "$root/dark.png"
[[ -s $root/dark.png ]]
# Verify actual appearance changes, rather than treating input-command exit as proof.
[[ $(magick "$root/window.png" -format '%[fx:p{10,80}.r>0.5]' info:) == 1 ]]
[[ $(magick "$root/dark.png" -format '%[fx:p{10,80}.r<0.5]' info:) == 1 ]]
# A blank area inside the HTML body; y=550 now intersects its Unicode text.
[[ $(magick "$root/window.png" -format '%[fx:p{700,700}.r>0.5]' info:) == 1 ]]
[[ $(magick "$root/dark.png" -format '%[fx:p{700,700}.r<0.5]' info:) == 1 ]]
# The versioned inline PNG is three bands: red, green, blue. Observe real
# image pixels and their order in both themes, including the RGBA/BGRA bridge.
for capture in window dark; do
  previous_x=-1
  band_y=''
  for color in 'r>0.98&&g<0.02&&b<0.02' 'g>0.98&&r<0.02&&b<0.02' 'b>0.98&&r<0.02&&g<0.02'; do
    read -r band_x current_y band_width band_height < <(
      magick "$root/$capture.png" -fx "$color" -trim -format '%X %Y %w %h\n' info:
    )
    printf '%s %s: %s %s %s %s\n' "$capture" "$color" "$band_x" "$current_y" "$band_width" "$band_height" >> "$root/inline-colors.log"
    (( band_width > 8 && band_height > 8 && band_x > previous_x ))
    [[ -z $band_y || $current_y == "$band_y" ]]
    previous_x=$band_x
    band_y=$current_y
  done
done
# Exercise the standard native text reader and the Wayland clipboard. This
# profile contains only synthetic mail; never capture a real user's message.
printf 'clipboard observer control' | wl-copy
[[ $(timeout 5 wl-paste --no-newline) == 'clipboard observer control' ]]
wtype -s 400 -M ctrl -M shift t -m shift -m ctrl -s 300 -M ctrl a -m ctrl -M ctrl c -m ctrl -s 300
# Clipboard ownership changes asynchronously; use the same bounded observer as
# the mailbox harness rather than treating a virtual-keyboard exit as completion.
for _ in {1..25}; do
  timeout 5 wl-paste --no-newline > "$root/reader-all.txt"
  grep -q 'Synthetic reader line 001' "$root/reader-all.txt" && break
  sleep .2
done
timeout 15 grim "$root/reader-selected.png"
grep -q 'Synthetic reader line 001' "$root/reader-all.txt"
grep -q 'Synthetic reader line 120' "$root/reader-all.txt"
grep -q 'Bonjour · Ciao · 世界' "$root/reader-all.txt"
# With all text selected, typing, deletion and paste must leave the body intact.
wtype -s 400 MUTATION -k BackSpace -M ctrl v -m ctrl -s 200
printf 'edit copy observer control' | wl-copy
wtype -s 400 -M ctrl a -m ctrl -M ctrl c -m ctrl -s 300
timeout 5 wl-paste --no-newline > "$root/reader-after-edit.txt"
cmp "$root/reader-all.txt" "$root/reader-after-edit.txt"
# Document-end navigation must scroll to, select and copy the final Unicode line.
wtype -s 400 -M ctrl -k End -m ctrl -M shift -k Home -m shift -M ctrl c -m ctrl -s 300
timeout 5 wl-paste --no-newline > "$root/reader-end.txt"
[[ $(cat "$root/reader-end.txt") == 'End of synthetic message · fin · 世界.' ]]
timeout 15 grim "$root/reader-end.png"
# Theme changes retain reader selection and never reopen a message.
wtype -s 400 -M ctrl -M shift d -m shift -m ctrl -s 1000
printf 'theme copy observer control' | wl-copy
wtype -s 400 -M ctrl c -m ctrl -s 300
timeout 5 wl-paste --no-newline > "$root/reader-after-theme.txt"
cmp "$root/reader-end.txt" "$root/reader-after-theme.txt"
# Search deliberately retires an open message, so exercise it after the reader
# assertions instead of expecting that old HTML to survive a changed query.
wtype -s 400 -M ctrl k -m ctrl -s 200 synthetic-query -s 300
timeout 15 grim "$root/search.png"
[[ -s $root/search.png ]]
if grep -Eiq 'panic|error:|fatal' "$root/client.log"; then
  printf '%s\n' 'Application reported a runtime failure; inspect client.log' >&2
  exit 1
fi
printf 'Native Wayland window, Blitz preview and read-only Unicode reader passed: %s\n' "$root"
