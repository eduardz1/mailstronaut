# Building, checking and packaging

## Building

```sh
nix develop --command cargo run -- --demo     # made-up mail, no accounts
nix develop --command bash ci/check.sh        # format, lints and tests
bash ci/nix-check.sh                          # the same as GitHub: package, tests, lints
nix build --no-update-lock-file
```

`nix develop` has a nightly Rust with Cranelift for quick debug builds, and Wild for linking. A few crates
with vector instructions that Cranelift lacks are compiled with LLVM; `.cargo/config.toml` lists them. The
package uses the stable compiler with LLVM, thin LTO and one unit of code.

Crane builds the dependencies as a package of their own, so that a change to our code compiles only our
code. `checks/package/cache-reuse.sh` shows whether that still holds after a change to the build.

After every change of `Cargo.lock`, `cargoHash` in `flake.nix` has to change too. An old build in the Nix
store can hide that, so `ci/nix-check.sh` compares the lock files first. To get the new hash, put a wrong one
in and build `.#mailstronaut-without-model.cargoDeps`.

`third-party/` has the source of the exact revision of Snix, for the time its server cannot be reached,
and a correction of GPUI.

## Checks on GitHub

`.github/workflows` runs `ci/nix-check.sh` in the minimal `nixos/nix` container, pinned by its digest. All
tools come from Nix. It takes about half an hour, and a new push cancels the one before.

## Checks in a window

```sh
bash checks/run.sh                            # all of them
bash checks/run.sh compose/gui sync/idle      # some
```

These start the application on a private desktop, with made-up mail on servers of their own, and use it with
mouse and keyboard. Your session, mail and keyring are not touched. Each leaves a log and pictures in
`target/checks/`.

The ones in Python import `checks/ui.py` and find everything by the name a screen reader says, so they do not
break when something moves. Write new ones this way:

```python
with App() as app:
    app.arrived()
    app.open("Dinner on Friday?", "Are you free")
    app.click("Archive")
```

`bash checks/run.sh daily/session` keeps such a session open, to try something by hand.

Two need more than the others. `search/meaning` needs the language model and a release build; its first lines
say how. A real screen reader, Orca, reads a message aloud in its own shell:

```sh
nix develop .#a11y-test --command bash checks/run.sh accessibility/names
```

These checks do not run on GitHub, and they cannot show what a real desktop or a real provider
does. Say which was tried.

## Home Manager

[CONFIGURATION.md](CONFIGURATION.md) describes the module. It writes the Nix file that the application reads,
and knows nothing of the options in it, so a new option needs no change there. Passwords never go into it.

## Flatpak

[flatpak/README.md](../flatpak/README.md) has the steps. It is built without a network from the sources that
Nix uses. The sandbox gets Wayland, the graphics card and the network, for mail. It gets no X11, no home
folder and no other programs: files, links, passwords, notifications and starting at login go through the
portals. If something needs more, show why first:
`org.a11y.Bus` is there because screen readers could not read the window without it.
