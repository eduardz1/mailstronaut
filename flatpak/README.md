# Flatpak

The Flatpak is built from the sources that the Nix package uses, without a network. It is not published yet.
Only x86-64 was tried. All commands run in the shell with the tools:

```sh
nix develop .#flatpak
```

## Once: the runtime

It goes into `target/flatpak-sdk`, so your own Flatpak installation is not touched.

```sh
bash flatpak/isolated.sh flatpak remote-add --user \
  --if-not-exists flathub https://flathub.org/repo/flathub.flatpakrepo
bash flatpak/isolated.sh flatpak install --user --noninteractive \
  --no-related --no-deps flathub \
  org.freedesktop.Platform/x86_64/26.08 \
  org.freedesktop.Platform.GL.default/x86_64/26.08 \
  org.freedesktop.Sdk/x86_64/26.08 \
  org.freedesktop.Sdk.Extension.rust-stable/x86_64/26.08 \
  org.freedesktop.Sdk.Extension.llvm22/x86_64/26.08
bash flatpak/isolated.sh bash flatpak/preflight.sh
```

`GL.default` has the graphics drivers, without which no window opens. It is no part of what is built, so its
version is not pinned. The last command compares the others with the commits in `sdk-lock.json`. If Flathub
has newer ones, get the right one with `flatpak update --user --commit=COMMIT REF` through `isolated.sh`.

## Building

```sh
bash flatpak/prepare.sh --update-pins    # after a change of the source; then commit the manifest
bash flatpak/build-and-install.sh
```

`prepare.sh` packs the application and its libraries into two archives in `target/flatpak/`, which are the
same bytes each time, and puts the language model beside them. Without `--update-pins` it stops when they are not the ones named in the manifest. The
build leaves its result in `target/flatpak-build.status` (0 is good) and `target/flatpak-build.log`.

## Checking

```sh
bash flatpak/check.sh                      # what matters most in a sandbox
bash flatpak/check.sh mailbox/recovery     # any other check written in Python
```

This runs [checks in a window](../docs/DELIVERY.md#checks-in-a-window) with the installed Flatpak in the
place of the application. `package/portals` uses the portals and dialogs of a real desktop; for the others a
stand-in answers.

## Languages for the spelling

The dictionaries come with the runtime, for English and the language of the desktop. For others, tell Flatpak
once and update:

```sh
flatpak config --user --set languages "en;fr;it"
flatpak update --user
```

Without `--user` for a Flatpak that is installed for the whole system.
