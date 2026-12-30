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
and a correction of GPUI. The vendored sources also get an empty `languages.toml`, which the loader of
Helix includes from the top of its repository.

## Checks on GitHub

`.github/workflows` runs `ci/nix-check.sh` in the minimal `nixos/nix` container, pinned by its digest. All
tools come from Nix. It takes about half an hour, and a new push cancels the one before.

### What everything costs

One of these checks, `checks.<system>.speed`, notices when a change makes the application slower. It opens a
window on a desktop without a graphics card, with 2,000 made-up messages, and starts, scrolls the list and a
message, goes over rows, opens and closes messages, gives the window another shape, searches, writes, rests
and reads 180 messages. A slow or busy computer must not make it fail, so it counts: how often the window and
each of its parts are drawn, the rows made, the pages painted, the strips of them that are new to the graphics
card, and the statements of the database. At rest there may be no frame, and next to no work. Memory may not
grow. `workspace/speed/limits.rs` has every limit, what it means and when to change it. Only the tests are
built with the counting.

```sh
nix build --print-build-logs .#checks.x86_64-linux.speed    # as on GitHub
bash checks/run.sh speed                                    # with a debug build
```

The counts do not show work that is slow but not repeated. For that, the time that the thread of the window
works is compared with a fixed sum on the same computer, with room for three times as much. So this finds
something that became several times slower, and not a tenth.

It cannot show whether a frame is ready within the 4 ms that a screen with 240 Hz leaves, because GitHub has
neither such a screen nor a graphics card. After a change to what is drawn, try that by hand, with the
released build and nothing else running, more than once, and with the version before for comparison:

```sh
WAYLAND_DEBUG=client nix run . -- --demo 2>&1 | python3 checks/frames.py
```

A laptop moves a program that has little to do to its slow cores, where the same frame takes up to twice as
long. With `taskset -c` and the fast ones, one sees which part of the time is ours.

Neither covers the first copy of mail from a server, the language model, or a screen reader, with which GPUI
draws everything in each frame.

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

Three need more than the others. `search/older` needs the language model, and `search/meaning` a release build as
well; their first lines say how. A real screen reader, Orca, reads a message aloud in its own shell:

```sh
nix develop .#a11y-test --command bash checks/run.sh accessibility/names
```

Except for `speed`, these checks do not run on GitHub, and they cannot show what a real desktop or a real provider
does. Say which was tried.

## Home Manager

[CONFIGURATION.md](CONFIGURATION.md) describes the module. It writes the Nix files that the application reads,
and knows nothing of the options in them, so a new option needs no change there. Passwords never go into it.

## Flatpak

[flatpak/README.md](../flatpak/README.md) has the steps. It is built without a network from the sources that
Nix uses. The sandbox gets Wayland, the graphics card and the network, for mail. It gets no X11, no home
folder and no other programs: files, links, passwords, notifications and starting at login go through the
portals. If something needs more, show why first:
`org.a11y.Bus` is there because screen readers could not read the window without it.
