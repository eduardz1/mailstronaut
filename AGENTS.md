# Mailstronaut implementation instructions

Mailstronaut is a working email client, heading for v0.1.0.
Only add features the user asked for, and keep what exists simple: shorten or remove code
before adding more. Say in comments and documents what is so and why, in plain words, and
not how it came to be: that is what the history is for.

Read docs/ARCHITECTURE.md and the document for the part you change before editing.
Preserve the user's requirements: Rust application code, GPUI Kit + Blitz, native Wayland and component light/dark themes, local-only lightweight classifier, native Nix configuration,
Home Manager direct use, Nix/Flatpak distribution, and minimal Nix-container CI.

- Develop and run checks through `nix develop`; do not use ambient Cargo/Rust as
  evidence for the pinned build. `nix flake check` is the package/check gate.
- The development shell selects pinned nightly Rust with Cranelift for debug/test
  builds and Wild for linking. Release uses LLVM, thin LTO and one codegen unit.
  Coordinate full Nix release builds instead of duplicating them across agents.
- Remove obsolete browser/toolkit build hooks when their dependencies are retired.
  New compiler/backend exceptions require a concrete diagnostic and narrow scope.
- Root Cargo.toml owns workspace metadata, dependencies and all lint groups.
  Members use `workspace = true` for dependencies/metadata/lints. Keep
  `members = ["crates/*"]`.
- Keep a file to one subject and below about 600 lines, and a function to what fits a
  screen. Tests longer than 100 lines go beside their module, in `module/tests.rs`.
- The database is `store/schema.sql`. A change to it raises `VERSION` in `store/schema.rs`
  and adds a step there; a test compares both ways to the same schema.
- After Cargo.lock changes, validate cargoHash against fresh vendor staging, even
  for workspace dependency references: staging includes Cargo.lock itself. A
  successful cached build is insufficient. `ci/nix-check.sh` compares workspace
  and vendored lock hashes before compilation to detect this stale-cache case.
- Keep the root Clippy policy strict and practical: `all`, `pedantic`, `nursery`
  plus selected checks for debug macros, unfinished code and unguarded unwraps.
  Do not enable the entire restriction or cargo group. Use narrow reasoned
  `#[expect]` only for demonstrated exceptions.
  Unsafe code in our workspace is forbidden. Avoid forks of large dependencies.
- Prefer the specified existing libraries. Do not reimplement MIME, TLS, OAuth,
  Nix evaluation, an HTML engine, a scheduler daemon or transformer architecture.
- Before custom UI, check GPUI Kit's existing components across the full catalog.
  Follow docs/INTERFACE.md's API mapping and pin limitations; Sidebar/Settings/Attachment are examples, not the entire list.
- After each implemented feature, show an actual current-app screenshot in chat
  from a private native Wayland profile with synthetic mail. Reference screenshots
  stay in ignored target/design-references and must not be committed or shipped.
- No fake HTML pane, alternative engine, plaintext
  secret fallback, hidden TOML config, remote classifier or untracked model fetch.
- Never fetch remote email resources by default, execute email scripts, log
  credentials/bodies, or include real mail in tests. Model input is untrusted data.
- docs/PLAN.md has the requirements and what is open. Check a row off only after it was
  actually tested, and say how in the commit. Distinguish local checks, CI, GUI/portal/runtime, live auth and distribution.

Routine checks:

```sh
nix develop --command bash ci/check.sh
nix flake check --no-update-lock-file --print-build-logs
nix build --no-update-lock-file
```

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
owns which files. Land by rebasing on `origin/main`,
checking again, then pushing as a fast-forward; never force-push `main`. Another thread's
uncommitted changes are not yours to discard. Run one full Nix package gate at a
time per machine. On `ci-py`, use `flock /builds/.mailstronaut-nix-gate.lock`.

The root disk on `ci-py` is small. A checkout's `target` can be a symlink into
`/mnt/data/mailstronaut/`; leave everything else on that disk alone.

Tests must establish behavior, not merely repeat implementation internals. Say plainly
which checks were not run.
