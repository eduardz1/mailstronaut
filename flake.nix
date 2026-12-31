{
  description = "Mailstronaut: Rust workspace, development environment, and checks";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  inputs.crane.url = "github:ipetkov/crane/d34be037e76a38deabf3b0e5605781e667f806f0";
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
      crane,
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
      pkgsFor =
        system:
        import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        };
      debugToolchainFor =
        pkgs:
        pkgs.rust-bin.selectLatestNightlyWith (
          toolchain:
          toolchain.default.override {
            extensions = [
              "rustc-codegen-cranelift-preview"
              "rust-src"
              "rust-analyzer"
            ];
          }
        );
      runtimeLibraries =
        pkgs: with pkgs; [
          wayland
          libxkbcommon
          fontconfig
          freetype
          libGL
          vulkan-loader
          libx11
          libxcursor
          libxi
          libxrandr
          libxcb
          openssl
          zstd
        ];
      # A desktop without a graphics card, for a window that nobody sees.
      desktopFor = pkgs: {
        environment = {
          LIBGL_DRIVERS_PATH = "${pkgs.mesa}/lib/dri";
          __EGL_VENDOR_LIBRARY_FILENAMES = "${pkgs.mesa}/share/glvnd/egl_vendor.d/50_mesa.json";
          MAILSTRONAUT_TEST_VULKAN_ICD = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.${pkgs.stdenv.hostPlatform.parsed.cpu.name}.json";
          FONTCONFIG_FILE = "${pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; }}";
        };
        programs = [
          pkgs.sway-unwrapped
          pkgs.wtype
          (pkgs.wlrctl.overrideAttrs (old: {
            # Keep a stable pointer capability for the isolated headless
            # fixture. The opt-in test tool mode does not patch the app.
            patches = (old.patches or [ ]) ++ [ ./nix/wlrctl-headless.patch ];
          }))
          pkgs.dbus
          pkgs.gnome-keyring
        ];
      };
      packageFor =
        pkgs:
        let
          # GPUI needs Rust 1.100, which can be newer than Nixpkgs' own compiler.
          craneLib = (crane.mkLib pkgs).overrideToolchain (p: p.rust-bin.stable.latest.default);
          pname = "mailstronaut";
          version = "0.1.0";
          target = pkgs.stdenv.hostPlatform.rust.rustcTarget;
          src = pkgs.lib.fileset.toSource {
            root = ./.;
            # Exclude the nightly-only .cargo development backend overrides;
            # this package uses the pinned stable LLVM toolchain.
            fileset = pkgs.lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./README.md
              ./LICENSE
              ./crates
              ./assets
              ./examples
              ./docs/CONFIGURATION.md
              ./checks/private-session.sh
              ./checks/accounts/credentials.sh
              ./checks/bus.sh
            ];
          };
          # fetchCargoVendor hashes its staging output. Keep its source limited
          # to Cargo.lock so application edits do not change dependency inputs.
          cargoHash = "sha256-FqTmI+8UZoaPUWxYDmnHROhIloTu2jIrqKkGfXnYgoo=";
          cargoDeps =
            (pkgs.rustPlatform.fetchCargoVendor {
              inherit pname version;
              hash = cargoHash;
              # Immutable upstream source cache; avoid requiring the Snix forge
              # during every clean CI build. Cargo's revision remains unchanged.
              nativeBuildInputs = [
                pkgs.gitMinimal
                pkgs.xz
              ];
              preBuild = ''
                mkdir -p "$TMPDIR/snix-source"
                tar -xJf ${./third-party/snix-f393b22.git.tar.xz} -C "$TMPDIR/snix-source"
                snix_repo="$TMPDIR/snix-source/repository"
                test "$(git --git-dir="$snix_repo" rev-parse HEAD)" = f393b22aa9b8e0e74c9e8d67f15454409299e510
                test "$(git --git-dir="$snix_repo" rev-parse HEAD^{tree})" = 45d3546fc8de18b759530d4d324812fc6e3272de
                export GIT_CONFIG_GLOBAL="$TMPDIR/mailstronaut-gitconfig"
                git config --file "$GIT_CONFIG_GLOBAL" protocol.file.allow always
                git config --file "$GIT_CONFIG_GLOBAL" "url.file://$snix_repo.insteadOf" https://git.snix.dev/snix/snix.git
              '';
              src = pkgs.lib.fileset.toSource {
                root = ./.;
                fileset = ./Cargo.lock;
              };
            }).overrideAttrs
              (old: {
                # Crane reads root config.toml. Keep sources at one immutable store
                # path across builders: CI's unsandboxed temporary paths differ.
                buildCommand = old.buildCommand + ''
                  chmod -R u+w "$out/source-registry-0/gpui_platform_linux-0.3.0"
                  patch -d "$out/source-registry-0/gpui_platform_linux-0.3.0" -p1 < ${./third-party/gpui-keymap.patch}
                  # Helix's loader includes this file from the top of its repository, where
                  # vendoring leaves nothing. Without its languages no list of them is needed.
                  touch "$(dirname "$out"/source-git-*/helix-loader-*)/languages.toml"
                  substitute "$out/.cargo/config.toml" "$out/config.toml" \
                    --subst-var-by vendor "$out"
                '';
              });
          common = {
            inherit pname version src;
            cargoVendorDir = cargoDeps;
            cargoExtraArgs = "--workspace --all-features --locked --offline --target ${target}";
            strictDeps = true;
            dontUseCmakeConfigure = true;
            dontUseNinjaBuild = true;
            dontUseNinjaCheck = true;
            dontUseNinjaInstall = true;
            nativeBuildInputs = with pkgs; [
              pkg-config
              makeWrapper
              clang
              cmake
              ninja
              python3
              perl
              libclang
              llvm
              cacert
            ];
            buildInputs = with pkgs; [
              libxkbcommon
              wayland
              fontconfig
              freetype
              openssl
              zstd
              libxcb
            ];
            LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
            CARGO_NET_OFFLINE = "true";
            CARGO_CACHE_AUTO_CLEAN_FREQUENCY = "never";
          };
          cargoArtifacts = craneLib.buildDepsOnly common;
          # Made from the lists of dependencies alone, so a change of the application keeps it.
          licences = craneLib.mkCargoDerivation (
            common
            // {
              pname = "mailstronaut-licences";
              src = craneLib.mkDummySrc common;
              cargoArtifacts = null;
              doInstallCargoArtifacts = false;
              buildPhaseCargoCommand = ''
                cargo metadata --format-version 1 --all-features --locked --offline \
                  --filter-platform ${target} > metadata.json
              '';
              installPhaseCommand = ''
                python3 ${./nix/licences.py} ${pkgs.spdx-license-list-data.text}/text \
                  < metadata.json > "$out"
              '';
            }
          );
        in
        craneLib.buildPackage (
          common
          // {
            inherit cargoArtifacts;
            # The compiled tests are for `checks.speed`, which needs the application built for speed.
            outputs = [
              "out"
              "tests"
            ];
            passthru = {
              inherit
                cargoDeps
                cargoArtifacts
                cargoHash
                licences
                ;
              # Builds only the trainer of the small classifier, with the same pinned inputs.
              trainer = craneLib.mkCargoDerivation (
                common
                // {
                  inherit cargoArtifacts;
                  pname = "mailstronaut-train-attention";
                  doInstallCargoArtifacts = false;
                  buildPhaseCargoCommand = ''
                    cargo build --release --locked --offline --target ${target} \
                      --package mailstronaut-models --example train_attention
                  '';
                  installPhaseCommand = ''
                    install -Dm755 target/${target}/release/examples/train_attention -t "$out/bin"
                  '';
                }
              );
            };
            nativeCheckInputs = [
              pkgs.dbus
              pkgs.gnome-keyring
            ];
            preBuild = ''
              # Reject source/lint failures before linking the large executable.
              cargo fmt --all -- --check
              cargo clippy --jobs "$NIX_BUILD_CORES" --release \
                --target ${pkgs.stdenv.hostPlatform.rust.rustcTarget} \
                --workspace --all-targets --all-features --locked --offline -- -D warnings
            '';
            postInstall = ''
              install -Dm444 ${
                pkgs.makeDesktopItem {
                  name = builtins.readFile ./assets/app-id;
                  desktopName = "Mailstronaut";
                  exec = "mailstronaut %u";
                  icon = builtins.readFile ./assets/app-id;
                  categories = [
                    "Network"
                    "Email"
                  ];
                  mimeTypes = [ "x-scheme-handler/mailto" ];
                }
              }/share/applications/*.desktop -t "$out/share/applications"
              install -Dm444 assets/icon.svg \
                "$out/share/icons/hicolor/scalable/apps/${builtins.readFile ./assets/app-id}.svg"
              install -Dm444 LICENSE -t "$out/share/licenses/mailstronaut"
              install -Dm444 ${licences} "$out/share/licenses/mailstronaut/CRATES"
            '';
            postFixup = ''
              wrapProgram "$out/bin/mailstronaut" --set-default CANDLE_NUM_THREADS 1 \
                --set-default MIMALLOC_PURGE_DELAY 100 \
                --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath (runtimeLibraries pkgs)}
            '';
            preCheck = ''
              export XDG_RUNTIME_DIR="$NIX_BUILD_TOP/renderer-runtime"
              export XDG_CACHE_HOME="$NIX_BUILD_TOP/renderer-cache"
              mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CACHE_HOME"
              chmod 700 "$XDG_RUNTIME_DIR"
              export SSL_CERT_FILE="${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt"
              export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath (runtimeLibraries pkgs)}:''${LD_LIBRARY_PATH:-}"
              export FONTCONFIG_FILE="${pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; }}"
            '';
            postCheck = ''
              # Reuse the just-tested workspace feature graph. Building only the
              # credential target again changes unified features and recompiles
              # dependencies even though its test executable already exists.
              cargo test --release --workspace --all-features --locked --offline \
                --target ${target} --no-run --message-format=json \
                > "$NIX_BUILD_TOP/private-fixtures.json"
              fixture_path() {
                python3 -c '
              import json, sys
              records = [json.loads(line) for line in open(sys.argv[1])]
              paths = [r["executable"] for r in records if r.get("target", {}).get("name") == sys.argv[2] and r.get("executable") and r.get("profile", {}).get("test")]
              assert len(paths) == 1, "expected one compiled test fixture"
              print(paths[0])
              ' "$NIX_BUILD_TOP/private-fixtures.json" "$1"
              }
              export CREDENTIAL_TESTS="$(fixture_path credentials)"
              export APP_TESTS="$(fixture_path mailstronaut)"
              for test in \
                "$CREDENTIAL_TESTS private_secret_service_round_trip_isolation_rotation_and_lock" \
                "$(fixture_path oauth) private_secret_service_oauth_rotation_is_serialized_and_revocation_stops_retries" \
                "$APP_TESTS account_actions::tests::private_cancellation_and_validation_never_unlock" \
                "$APP_TESTS account_actions::tests::private_automatic_access_never_unlocks"; do
                bash checks/private-session.sh bash checks/accounts/credentials.sh $test
              done
              bash checks/private-session.sh bash checks/bus.sh
              install -Dm755 "$APP_TESTS" "$tests/bin/mailstronaut-tests"
            '';
            meta = {
              description = "Native Wayland email client built with GPUI Kit and Blitz; development prototype";
              homepage = "https://github.com/eduardz1/mailstronaut";
              license = pkgs.lib.licenses.gpl3Only;
              mainProgram = "mailstronaut";
              platforms = systems;
            };
          }
        );
    in
    {
      homeManagerModules.default = import ./nix/home-manager.nix self;

      packages = forAllSystems (
        system:
        let
          pkgs = pkgsFor system;
        in
        {
          mailstronaut =
            let
              application = self.packages.${system}.mailstronaut-without-model;
            in
            pkgs.symlinkJoin {
              pname = "mailstronaut";
              inherit (application) version meta;
              paths = [ application ];
              nativeBuildInputs = [ pkgs.makeWrapper ];
              postBuild = ''
                wrapProgram "$out/bin/mailstronaut" \
                  --set-default MAILSTRONAUT_MODEL_DIR ${self.packages.${system}.semantic-model}
              '';
            };
          # The same application, about 460 MB smaller: rules alone find priority mail, and
          # search finds only the words you type.
          mailstronaut-without-model = packageFor pkgs;
          # Retrains the attention classifier; crates/mailstronaut-models/training explains it.
          attention-weights = pkgs.runCommand "mailstronaut-attention-weights" { } ''
            mkdir "$out"
            ${self.packages.${system}.mailstronaut-without-model.trainer}/bin/train_attention \
              ${self.packages.${system}.semantic-model} "$out/attention.bin"
          '';
          semantic-model = import ./nix/semantic-model.nix { inherit pkgs; };
          default = self.packages.${system}.mailstronaut;
        }
      );

      # Models of up to 600 MB each, so not among the packages that `nix flake check` builds.
      legacyPackages = forAllSystems (system: {
        translations = import ./nix/translations.nix { pkgs = pkgsFor system; };
      });

      checks = forAllSystems (
        system:
        let
          pkgs = pkgsFor system;
        in
        {
          workspace = self.packages.${system}.mailstronaut-without-model;
          # Apart from the package, which people who build it themselves get without a desktop.
          speed =
            let
              desktop = desktopFor pkgs;
            in
            pkgs.runCommand "mailstronaut-speed"
              (
                desktop.environment
                // {
                  nativeBuildInputs = desktop.programs ++ [ pkgs.python3 ];
                  APP_TESTS = "${self.checks.${system}.workspace.tests}/bin/mailstronaut-tests";
                  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (runtimeLibraries pkgs);
                }
              )
              ''
                cp -r ${./checks} checks
                set -o pipefail
                bash checks/private-session.sh bash checks/speed.sh | tee "$out"
              '';
          # The real module and the installed binary in a disposable HOME. Home Manager
          # itself supplies only option plumbing here, so it is stubbed, not activated.
          home-manager-module = import ./nix/home-manager-check.nix { inherit self pkgs; };
          nix-format = pkgs.runCommand "mailstronaut-nix-format" { nativeBuildInputs = [ pkgs.nixfmt ]; } ''
            nixfmt --check ${self}/flake.nix ${self}/examples/config.nix ${self}/examples/home-manager.nix ${self}/nix/home-manager.nix ${self}/nix/home-manager-check.nix ${self}/nix/semantic-model.nix ${self}/nix/translations.nix
            touch "$out"
          '';
          ci-lint =
            pkgs.runCommand "mailstronaut-ci-lint"
              {
                nativeBuildInputs = [
                  pkgs.actionlint
                  pkgs.shellcheck
                ];
              }
              ''
                actionlint ${self}/.github/workflows/ci.yml
                cd ${self}
                find ci checks flatpak nix -name '*.sh' -exec shellcheck -x {} +
                touch "$out"
              '';
        }
      );

      devShells = forAllSystems (
        system:
        let
          pkgs = pkgsFor system;
        in
        {
          # Optional packaging tools; SDKs stay in the isolated project installation.
          flatpak = self.devShells.${system}.default.overrideAttrs (old: {
            nativeBuildInputs = old.nativeBuildInputs ++ [
              pkgs.flatpak
              pkgs.flatpak-builder
              pkgs.bubblewrap
              pkgs.curl
              pkgs.jq
              pkgs.appstream
              pkgs.gnutar
              pkgs.xz
            ];
          });
          # Exercise actual screen-reader speech on the private accessibility bus.
          a11y-test = self.devShells.${system}.gui-test.overrideAttrs (_: {
            MAILSTRONAUT_ORCA = "${pkgs.orca}/bin/orca";
            MAILSTRONAUT_SPEECHD = "${pkgs.speechd}";
          });
          # Optional isolated-window acceptance tools; retain every development
          # toolchain/environment setting without relying on inputsFrom.
          gui-test = self.devShells.${system}.default.overrideAttrs (
            old:
            let
              desktop = desktopFor pkgs;
            in
            desktop.environment
            // {
              MAILSTRONAUT_ATSPI_LIBEXEC = "${pkgs.at-spi2-core}/libexec";
              # The desktop portals, their dialogs, and what keeps the key of a sandbox.
              MAILSTRONAUT_PORTALS = "${pkgs.xdg-desktop-portal} ${pkgs.xdg-desktop-portal-gtk} ${pkgs.gnome-keyring}";
              # Asks for the password of a keyring.
              MAILSTRONAUT_PROMPTER = "${pkgs.gcr_3}/libexec/gcr-prompter";
              # Checks written in Python read the accessibility tree over D-Bus.
              PYTHONPATH = "${pkgs.python3Packages.jeepney}/${pkgs.python3.sitePackages}";
              nativeBuildInputs =
                old.nativeBuildInputs
                ++ desktop.programs
                ++ [
                  pkgs.strace
                  pkgs.grim
                  pkgs.wl-clipboard
                  pkgs.imagemagick
                  pkgs.flatpak
                  pkgs.zenity
                  pkgs.libsecret
                  # The AT-SPI bus, registry and status service for accessibility-tree acceptance.
                  pkgs.at-spi2-core
                  # A disposable real IMAP server for sync, flag and move acceptance.
                  pkgs.dovecot
                ];
            }
          );
          default = pkgs.mkShell {
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (runtimeLibraries pkgs);
            LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
            SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
            shellHook = ''
              export CARGO_BUILD_JOBS="''${CARGO_BUILD_JOBS:-$(nproc)}"
              export CMAKE_BUILD_PARALLEL_LEVEL="$CARGO_BUILD_JOBS"
              export MAKEFLAGS="-j$CARGO_BUILD_JOBS"
              export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath (runtimeLibraries pkgs)}:$LD_LIBRARY_PATH"
            '';
            CARGO_UNSTABLE_CODEGEN_BACKEND = "true";
            CARGO_UNSTABLE_PROFILE_RUSTFLAGS = "true";
            CARGO_PROFILE_DEV_CODEGEN_BACKEND = "cranelift";
            CARGO_PROFILE_TEST_CODEGEN_BACKEND = "cranelift";
            CARGO_PROFILE_RELEASE_CODEGEN_BACKEND = "llvm";
            CARGO_PROFILE_DEV_RUSTFLAGS = "-Clinker=${pkgs.clang}/bin/clang -Clink-arg=--ld-path=${pkgs.wild}/bin/wild";
            CARGO_PROFILE_TEST_RUSTFLAGS = "-Clinker=${pkgs.clang}/bin/clang -Clink-arg=--ld-path=${pkgs.wild}/bin/wild";
            packages = with pkgs; [
              (debugToolchainFor pkgs)
              clang
              wild
              cmake
              ninja
              python3
              perl
              libclang
              llvm
              pkg-config
              libxkbcommon
              wayland
              fontconfig
              freetype
              openssl
              zstd
              libxcb
              nixfmt
              git
              actionlint
              shellcheck
              time
              openssl
            ];
          };
        }
      );

      formatter = forAllSystems (system: (pkgsFor system).nixfmt);
    };
}
