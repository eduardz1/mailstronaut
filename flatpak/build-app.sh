#!/usr/bin/env bash
# Runs inside the Flatpak module. Builds the application offline from the pinned vendor tree and
# installs its binary and the files beside it; nothing is fetched from the network during the build.
set -euo pipefail
build_jobs=$(nproc)
export CARGO_BUILD_JOBS="$build_jobs"
export CMAKE_BUILD_PARALLEL_LEVEL="$build_jobs"
export MAKEFLAGS="-j$build_jobs"
mkdir -p "$CARGO_HOME"
vendor_root=/run/build/mailstronaut/vendor
cp "$vendor_root/.cargo/config.toml" "$CARGO_HOME/config.toml"
cargo fetch --frozen --offline
cargo build --frozen --offline --release --package mailstronaut --jobs "$build_jobs"
install -Dm755 target/release/mailstronaut "$FLATPAK_DEST/bin/mailstronaut"
# The desktop entry and metainfo are shipped beside the application; the icon comes from the
# application's own assets.
install -Dm644 io.github.eduardz1.Mailstronaut.desktop \
  "$FLATPAK_DEST/share/applications/io.github.eduardz1.Mailstronaut.desktop"
install -Dm644 io.github.eduardz1.Mailstronaut.metainfo.xml \
  "$FLATPAK_DEST/share/metainfo/io.github.eduardz1.Mailstronaut.metainfo.xml"
install -Dm644 assets/icon.svg \
  "$FLATPAK_DEST/share/icons/hicolor/scalable/apps/io.github.eduardz1.Mailstronaut.svg"
install -Dm644 LICENSE CRATES -t "$FLATPAK_DEST/share/licenses/io.github.eduardz1.Mailstronaut"
# The local model, which the manifest pins by hash, and its license.
mkdir -p "$FLATPAK_DEST/share/mailstronaut"
cp -R ../model "$FLATPAK_DEST/share/mailstronaut/model"
install -Dm644 crates/mailstronaut-models/models/LICENSE-MiniLM \
  "$FLATPAK_DEST/share/mailstronaut/model/LICENSE"
