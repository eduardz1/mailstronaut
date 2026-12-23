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
  org.freedesktop.Sdk/x86_64/26.08 \
  org.freedesktop.Sdk.Extension.rust-stable/x86_64/26.08 \
  org.freedesktop.Sdk.Extension.llvm22/x86_64/26.08
bash flatpak/isolated.sh bash flatpak/preflight.sh
```

The last command compares them with the commits in `sdk-lock.json`. If Flathub has newer ones, get the right
one with `flatpak update --user --commit=COMMIT REF` through `isolated.sh`.

## Building

```sh
bash flatpak/prepare.sh --update-pins    # after a change of the source; then commit the manifest
bash flatpak/build-and-install.sh
```

`prepare.sh` packs the application and its libraries into two archives in `target/flatpak/`, which are the
same bytes each time, and puts the language model beside them. Without `--update-pins` it stops when they are not the ones named in the manifest. The
build leaves its result in `target/flatpak-build.status` (0 is good) and `target/flatpak-build.log`.

If the computer cannot mount `rofiles-fuse`, set `MAILSTRONAUT_FLATPAK_DISABLE_ROFILES_FUSE=1`.

## Checking

```sh
nix develop .#gui-test --command bash flatpak/check.sh
```

This uses the installed Flatpak without a network, in a private session with made-up mail: its commands, the
window, the keyring, files and portals. The portals of a real desktop have to be tried by hand
([PLAN.md](../docs/PLAN.md)).
