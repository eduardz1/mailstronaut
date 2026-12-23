# Flatpak from the current Nix inputs

Use the optional pinned tools without adding Flatpak tools to the default shell:

```sh
nix develop .#flatpak
```

The SDK goes into an installation of its own below `target/p01-flatpak`, which
`flatpak/isolated.sh` selects, so your own Flatpak installation is not touched.
Install the four parts once, from inside the shell above:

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

The last command checks that they are the commits in `flatpak/sdk-lock.json`. If
Flathub has newer ones, get the pinned commit with
`flatpak update --user --commit=COMMIT REF` through `isolated.sh`. Building the
application never downloads an SDK. Only x86_64 has been tried.

Generate the manifest's two archives directly from the Nix package inputs:

```sh
bash flatpak/prepare.sh
```

This realizes only the standard vendored sources, not a package compilation. The
workspace, package source and vendor lockfiles must agree. The source excludes
the nightly development Cargo settings. The vendor configuration's placeholder
is resolved for the SDK's path, and app/vendor remain siblings. Archives use
normalized metadata and multithreaded XZ compression with fixed block boundaries;
temporary copies are removed on success and failure. Only the two compressed archives are
retained in `target/p10-flatpak/`. The target can reside on the larger CI disk.

When a maintainer changes application source or Cargo.lock, review those changes
and explicitly refresh the archive hashes, then commit the manifest:

```sh
bash flatpak/prepare.sh --update-pins
```

Normal preparation rejects stale pins without changing the manifest or replacing
the previously published archives. The archives exclude `flatpak/`, so updating
their manifest pins does not change their own input. Repeating preparation with
the same pinned inputs must produce the same archive hashes.
XZ's [`--no-adjust` and threaded mode](https://tukaani.org/xz/man/xz.1.html)
allow worker counts to vary without switching to a different stream encoding.

Build and install into the isolated project installation:

```sh
bash flatpak/build-and-install.sh
```

This acquires the shared package-gate lock, prepares/verifies the archives, checks
the installed SDK pins and builds with downloads disabled. It deploys the app
from the local repository using the preinstalled runtime. On a host where the
builder cannot mount `rofiles-fuse`, set
`MAILSTRONAUT_FLATPAK_DISABLE_ROFILES_FUSE=1` to use the builder's copy-based cache.
Its fresh numeric
receipt is `target/p10-flatpak-build.status`; read the complete
`target/p10-flatpak-build.log` as well. `0` proves build/install, not GUI or real
desktop portal acceptance. Use the private native smoke/portal/attachment
walkthroughs separately:

```sh
nix develop .#gui-test --command bash flatpak/check.sh
```

This tests the installed app's CLI/configuration, private Wayland window and
synthetic portal/keyring/attachment flows with network unshared. It uses private
profiles and the existing fixtures, with no real mail. Set
`MAILSTRONAUT_PORTAL_FIXTURE`, `MAILSTRONAUT_SEED_FIXTURE` and
`MAILSTRONAUT_CREDENTIAL_FIXTURE` to reuse compatible
prebuilt workspace fixture binaries. It does not establish the
desktop's own portals or document grants.

The manifest is native Wayland, with no X11 socket or broad home access. These
local archives are reproducible build inputs, not a published release repository.
Shipping/signing the resulting app and model/portal acceptance remain separate
tasks ([PLAN.md](../docs/PLAN.md)).
