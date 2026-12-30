# Mailstronaut implementation instructions

Mailstronaut is a working email client, heading for v0.1.0.
Only add features the user asked for, and keep what exists simple: shorten or remove code
before adding more. Say in comments and documents what is so and why, in plain words, and
not how it came to be: that is what the history is for.

Read docs/ARCHITECTURE.md and the document for the part you change before editing.
Preserve the user's requirements: Rust application code, GPUI Kit + Blitz, native Wayland and component light/dark themes, local-only lightweight classifier, native Nix configuration,
Home Manager direct use, Nix/Flatpak distribution, and minimal Nix-container CI.

- Develop and run checks through `nix develop`; do not use ambient Cargo/Rust as
  evidence for the pinned build. `ci/nix-check.sh` is the package/check gate.
- The development shell selects pinned nightly Rust with Cranelift for debug/test
  builds and Wild for linking. Release uses LLVM, thin LTO and one codegen unit.
  Coordinate full Nix release builds instead of duplicating them across agents.
- New compiler/backend exceptions require a concrete diagnostic and narrow scope.
- Root Cargo.toml owns workspace metadata, dependencies and all lint groups.
  Members use `workspace = true` for dependencies/metadata/lints. Keep
  `members = ["crates/*"]`.
- Keep a file to one subject and below about 600 lines, and a function to what fits a
  screen. Tests longer than 100 lines go beside their module, in `module/tests.rs`.
- The database is `store/schema.sql`. A change to it raises `VERSION` in `store/schema.rs`
  and adds a step there; a test compares both ways to the same schema.
- After every change of Cargo.lock, update cargoHash as docs/DELIVERY.md says. A
  successful cached build does not show that it is right; `ci/nix-check.sh` does.
- Keep the root Clippy policy strict and practical: `all`, `pedantic`, `nursery`
  plus selected checks for debug macros, unfinished code and unguarded unwraps.
  Do not enable the entire restriction or cargo group. Use narrow reasoned
  `#[expect]` only for demonstrated exceptions.
  Unsafe code in our workspace is forbidden. Avoid forks of large dependencies.
- Prefer the specified existing libraries. Do not reimplement MIME, TLS, OAuth,
  Nix evaluation, an HTML engine, a scheduler daemon or transformer architecture.
- Before custom UI, check GPUI Kit's existing components across the full catalog.
  Follow the component table in docs/INTERFACE.md and its section "Where the
  components need care".
- After each change that can be seen, follow "Looking at it" in docs/INTERFACE.md and
  show the picture in chat. Reference screenshots stay in ignored
  target/design-references and must not be committed or shipped.
- No fake HTML pane, alternative engine, plaintext
  secret fallback, hidden TOML config, remote classifier or untracked model fetch.
- Never fetch remote email resources by default, execute email scripts, log
  credentials/bodies, or include real mail in tests. Model input is untrusted data.
- docs/PLAN.md has the requirements and what is open. Check a row off only after it was
  actually tested, and say how in the commit. Distinguish local checks, CI, GUI/portal/runtime, live auth and distribution.

Checks:

```sh
nix develop --command bash ci/check.sh      # while working: format, lints, tests
bash checks/run.sh compose/gui sync/idle    # in a window: name those for what you changed
bash ci/nix-check.sh                        # before a pull request: the same as GitHub
nix build --no-update-lock-file             # the package with the language model
```

Of the checks in a window, GitHub runs only `speed`, so run the others here.
docs/DELIVERY.md describes them.

## Builds and concurrent threads

Build and run the pinned Nix checks locally or on the CI runner. For remote builds,
`ci/remote.sh` syncs the working tree to `ci-py` and runs a command there. Use a
distinct `MAILSTRONAUT_REMOTE_DIR` for each remote checkout. The main checkout
uses the default, `mailstronaut-dev`.

```sh
bash ci/remote.sh nix develop --command bash ci/check.sh
bash ci/remote.sh --fetch 'target/box.*/*.png' nix develop .#gui-test --command ...
```

Agent threads may work at the same time in separate checkouts after agreeing who
owns which files. Each change gets a branch and a pull request of its own: rebase on
`origin/main` and check again before opening it. Do not push to `main`. Another thread's
uncommitted changes are not yours to discard. Run one full Nix package gate at a
time per machine. On `ci-py`, use `flock /builds/.mailstronaut-nix-gate.lock`.

The root disk on `ci-py` is small. A checkout's `target` can be a symlink into
`/mnt/data/mailstronaut/`; leave everything else on that disk alone.

Tests must establish behavior, not merely repeat implementation internals. Say plainly
which checks were not run.
