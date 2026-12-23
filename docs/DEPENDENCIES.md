# Dependency decisions

Research snapshot: 2026-10-30; semantic connector updated 2026-11-13; every
direct dependency moved to its current release 2026-12-22. The current UI is **GPUI Kit + Blitz**. The
previous toolkit/browser graph is retired. Versions below describe the selected
integration, not completed runtime, privacy or distribution acceptance. Add actual
dependencies centrally and commit the lockfile and Nix vendor hash together.

## Selected building blocks

| Component / initial version | Intended use and feature choices | Primary evidence |
| --- | --- | --- |
| Nix build: Crane, git `d34be037e76a38deabf3b0e5605781e667f806f0` | Standard dependency artifact cache for stable LLVM release builds; reuse `buildDepsOnly` output in `buildPackage`, with identical immutable vendor paths and strict Clippy/tests. No application runtime dependency. | [Pinned builder](https://github.com/ipetkov/crane/blob/d34be037e76a38deabf3b0e5605781e667f806f0/lib/buildDepsOnly.nix), [artifact hook](https://github.com/ipetkov/crane/blob/d34be037e76a38deabf3b0e5605781e667f806f0/lib/setupHooks/installCargoArtifactsHook.sh) |
| `gpui-kit` `=1.1.0` | Application facade, standard components and embedded assets, with the GPUI family it selects. Reuse Sidebar, Settings/SettingField and Attachment/AttachmentGroup for their mail workflows; see INTERFACE.md. Import through `gpui_kit` reexports rather than independently selecting GPUI. Default component/assets only; no JavaScript shell. | [Kit documentation](https://gpui-kit.com/docs/getting-started/), [published API](https://docs.rs/gpui-kit/1.1.0/gpui_kit/), [Sidebar](https://gpui-kit.com/component/sidebar/), [Settings](https://gpui-kit.com/component/settings/), [Attachment](https://gpui-kit.com/component/attachment/) |
| `blitz-dom`, `blitz-html`, `blitz-paint`, `blitz-traits` `=0.3.0-beta.8` | Parse HTML, resolve CSS/layout and paint. Disable defaults throughout; enable DOM system-fonts, floats and complex-scripts. No network provider, SVG renderer, file-input or custom-widget capability. See RENDERING.md for the passive resource boundary and remaining proof. | [Blitz](https://github.com/DioxusLabs/blitz), [DOM configuration](https://docs.rs/blitz-dom/0.3.0-beta.8/blitz_dom/struct.DocumentConfig.html) |
| `anyrender` `=0.16.0`, `anyrender_vello_cpu` `=0.20.0`, `peniko` `=0.6.1` | Existing CPU raster backend with multithreading; `HtmlDocument::resolve`, `blitz_paint::paint_scene`, `ImageRenderer::render_to_vec`. Owned bounded pixels cross to GPUI `RenderImage`; convert RGBA to GPUI's BGRA. `night.rs` implements AnyRender's `PaintScene` to adapt colors for the dark theme, which is why its color crate is named directly. No custom GPU interop or foreign window. | [AnyRender](https://docs.rs/anyrender/0.16.0/anyrender/), [CPU backend](https://docs.rs/anyrender_vello_cpu/0.20.0/anyrender_vello_cpu/) |
| `image` `0.25`, defaults off | Standard PNG/JPEG/GIF/WebP signature/dimension/limited decode (first frame of an animation) and RGBA frame container. The renderer validates MIME, encoded and aggregate decoded budgets before installing pixels in Blitz. Cached HTML extracts MIME images on its owner worker and omits invalid resources. Decoder allocation limits are best-effort; no general SVG email capability. | [Image](https://docs.rs/image/0.25.10/image/) |
| `tokio` `1`, `tokio-util` `0.7`, `futures-util` `0.3` | One engine runtime; bounded channels, timers, cancellation tokens, async IMAP streams. Enable only rt-multi-thread/macros/net/io-util/sync/time/fs/process/signal as used. Test-util in dev only. | [Tokio](https://docs.rs/tokio/latest/tokio/), [cancellation](https://docs.rs/tokio-util/latest/tokio_util/sync/struct.CancellationToken.html) |
| `async-imap` `0.12.0` | Defaults off, `runtime-tokio`; UID fetch/store/search/move/copy, CAPABILITY, IDLE. It accepts an already-secured stream; no TLS implementation inside this library. Check extension methods before promising QRESYNC/CONDSTORE. | [API and STARTTLS](https://docs.rs/async-imap/0.12.0/async_imap/), [IDLE](https://docs.rs/async-imap/0.12.0/async_imap/extensions/idle/) |
| `tokio-rustls` `0.26`, `rustls` `0.23`, `rustls-native-certs` `0.8` | TLS for IMAP and custom institutional CAs; choose one crypto provider consistently after checking the unified graph. Authenticate only after certificate/hostname validation and required STARTTLS. Host roots/native and runtime roots/Flatpak; explicit extra CA files supported, no accept-invalid-certificate option. | [Rustls](https://docs.rs/rustls/latest/rustls/), [Tokio adapter](https://docs.rs/tokio-rustls/latest/tokio_rustls/), [roots](https://docs.rs/rustls-native-certs/latest/rustls_native_certs/) |
| `lettre` `0.11.26` | Defaults off; `builder`, `smtp-transport`, `tokio1-rustls`, `aws-lc-rs`, `rustls-native-certs`. This selects Tokio/Rustls and host roots without the convenience `rustls-tls` feature's WebPKI roots; test the final unified provider/root graph. Builds MIME and submits using `AsyncSmtpTransport<Tokio1Executor>`, Credentials and XOAUTH2 mechanism. Use mandatory STARTTLS/implicit TLS builders. | [Features](https://docs.rs/crate/lettre/0.11.26/features), [SMTP](https://docs.rs/lettre/0.11.26/lettre/transport/smtp/) |
| `mime_guess` `2.0.5` | Defaults off. The type of an attached file, from its name, in a message being sent. A table of names only; it never reads the file. | [API](https://docs.rs/mime_guess/2.0.5/mime_guess/) |
| `mail-parser` `1.0.6` | RFC headers/MIME/charsets, text and HTML alternatives, attachments, deterministic preview helpers. Enable `full_encoding` for real mail. The focused P03 projection uses bounded parsing and checked text decoding; inline OpenPGP detection is a bounded marker check, not cryptographic parsing. Test the 1.0 API rather than copying old 0.9 Hylki examples. | [API](https://docs.rs/mail-parser/1.0.0/mail_parser/) |
| `calcard` `0.3.14` | Calendar data in invitations: parsing, time zones under all their names, and writing the answer. By the authors of `mail-parser`; it brings an older version of that along. No repeated event is unrolled. | [calcard](https://docs.rs/calcard/0.3.14/calcard/) |
| `linkify` `0.12` | Finds web addresses in plain-text mail, which is shown as a page like any other message. Addresses without a scheme are not guessed. | [API](https://docs.rs/linkify/0.12.0/linkify/) |
| `mail-threading` `0.1.5` | Implemented account-local RFC5256/JWZ grouping with `thread_messages_with`, subject merging and phantom pruning disabled. Recursive ancestry runs in a bounded same-executable metadata child. The 37-case upstream corpus and application identity/revision tests pass; native provider thread IDs remain future work. | [API and conformance scope](https://docs.rs/mail-threading/0.1.5/mail_threading/) |
| `oauth2` `=5.0.0`, `reqwest` `=0.13.5` | Implemented public-client S256/CSRF/code exchange and refresh. OAuth2 defaults off, timing-resistant secret comparisons; Reqwest defaults off, Rustls/native roots. A bounded adapter implements the standard async HTTP interface with redirects disabled and at most 64 KiB retained response body. No hand-built token response parsing. | [OAuth2](https://docs.rs/oauth2/5.0.0/oauth2/), [Google native apps](https://developers.google.com/identity/protocols/oauth2/native-app) |
| `oo7` `=0.7.3`, `secrecy` `=0.10.3` | Implemented scoped credential adapter: async `oo7::Keyring::new`, native Secret Service and Flatpak portal-backed encrypted storage selected by library. Defaults off, `async-std`, `native_crypto`, matching GPUI's oo7 runtime selection. Await credential futures from the existing Tokio mail runtime; revalidate the private Secret Service fixtures with this unified graph. Construction/unlock are foreground-only; reads/writes report locked state. Account/reference/purpose identity, zeroizing redacted values, bounded operations, no plaintext fallback or shell password commands. Native fixture acceptance is in P02 evidence; Flatpak portal remains unverified. | [Keyring](https://docs.rs/oo7/0.7.3/oo7/enum.Keyring.html), [backend guidance](https://docs.rs/oo7/0.7.3/oo7/) |
| `rusqlite` `=0.43.0`, `rusqlite_migration` `=2.9.0` | Bundled SQLite/FTS5 and one bounded blocking store owner. | [SQLite binding](https://docs.rs/rusqlite/0.43.0/rusqlite/), [migrations](https://docs.rs/rusqlite_migration/2.9.0/rusqlite_migration/) |
| `ammonia` `4.2.6` | Maintained HTML allowlist sanitizer. Defaults alone are not a full email CSS/resource policy. Keep narrowly allowed email layout/style only with engine-level network enforcement and CSS fixtures. | [Sanitizer](https://docs.rs/ammonia/4.2.6/ammonia/) |
| `snix-serde` + `snix-eval` git `f393b22aa9b8e0e74c9e8d67f15454409299e510` | Existing pure Nix evaluator and Serde bridge, repo `https://git.snix.dev/snix/snix.git`, packages under `snix/`. `from_str::<Config>` uses a pure strict evaluator; no external Nix executable, store/build/glue daemon. API unstable; isolate and prove P02. Audit default evaluator features/closure size. | [Serde](https://snix.dev/rustdoc/snix_serde/), [exact bridge source](https://git.snix.dev/snix/snix/src/commit/f393b22aa9b8e0e74c9e8d67f15454409299e510/snix/serde/src/de.rs), [scope and instability](https://snix.dev/about/) |
| `serde` `1`, `serde_json` `1`, `thiserror` `2` | Typed configuration/domain DTOs and errors; JSON only for model config, fixture data and upstream tools, never the user's hidden config. Reject unknown config fields. | [Serde](https://serde.rs/), [Thiserror](https://docs.rs/thiserror/latest/thiserror/) |
| `rmcp` `3.17.0`; `schemars` `1.2.3` | The official Rust SDK of the Model Context Protocol, with only its server, macros and standard streams. `mailstronaut mcp` uses it and passes questions to the running application over the session bus. No HTTP transport. | [rmcp](https://docs.rs/rmcp/3.17.0/rmcp/) |
| `candle-core`, `candle-nn`, `candle-transformers` `0.11.1`; `tokenizers` `1.0.0` | Defaults off for accelerators; CPU safetensors inference through existing model classes. Our tokenizers enables only the word-piece/unigram models and normalizers the pinned models use. No CUDA/ONNX/Python/model server in the application baseline. BERT embeddings and XLM-R classification remain distinct heads/models. Translation uses Marian models with the same crates; `whatlang` tells which language a text is in. | [Existing classifier model](https://docs.rs/candle-transformers/0.11.0/candle_transformers/models/xlm_roberta/struct.XLMRobertaForSequenceClassification.html), [Candle core manifest](https://github.com/huggingface/candle/blob/0.11.0/candle-core/Cargo.toml), [tokenizers](https://docs.rs/tokenizers/1.0.0/tokenizers/) |
| `jiff` `1.1` | GPUI Kit's date components speak jiff; `civil.rs` converts at that boundary and nowhere else. | [Jiff](https://docs.rs/jiff/latest/jiff/) |
| `unicode-normalization` `0.1` | Already in the graph; lets recipient suggestions find "Hélène" when "helene" is typed. | [Normalization](https://docs.rs/unicode-normalization/latest/unicode_normalization/) |
| `chrono` `0.4`, `chrono-tz` `0.10`, `interim` `0.2.1`, `regex` `1` | Retain Chrono TZ reminder persistence/civil-time behavior. Prefer GPUI Kit date components when restoring the native picker. Deadline matching/parsing remains a separate P09 gate; bounded FR/IT token adapters may normalize to the existing English parser, with explicit evidence and ambiguity handling. | [Interim](https://docs.rs/interim/0.2.1/interim/), [Chrono TZ](https://docs.rs/chrono-tz/latest/chrono_tz/) |
| `hyper` `=1.13.1`, `hyper-util` `=0.1.22`, `http-body-util` `=0.1.5` | Existing Hyper graph reused for a bounded HTTP/1 loopback callback; no custom HTTP parser. Tokio adapter, short-lived listener, fixed static responses. | [HTTP/1 server](https://docs.rs/hyper/1.13.1/hyper/server/conn/http1/struct.Builder.html) |
| `ashpd` `=0.14.3`, `zbus` `6.8.0` | Reuse GPUI's async-I/O desktop graph for explicit browser sign-in, validated web links and reminder notifications; background permission remains planned. Do not enable both ASHPD async-io and Tokio. Existing zbus with Tokio owns single-instance session activation and private test fixtures; mail transport stays Tokio. ASHPD Uri is not a URL validator. Desktop/Flatpak portal permissions, caller-token foreground focus and real-provider authorization remain separate acceptance. | [ASHPD](https://docs.rs/ashpd/0.14.3/ashpd/), [D-Bus activation](https://specifications.freedesktop.org/desktop-entry/latest/dbus.html), [Background protocol](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Background.html) |
| `directories` `6`, `uuid` `1`, `sha2` `0.11`, `url` `2`, `tracing` `0.1`, `tracing-subscriber` `0.3` | XDG locations, stable local IDs, hashes, web and `mailto:` URL parsing, redacted diagnostics. Prefer transitive-compatible versions, narrow features. Select localization when implemented; keep it separate from toolkit types. | [Directories](https://docs.rs/directories/latest/directories/), [Tracing](https://docs.rs/tracing/latest/tracing/) |
| `rustix` `1`, feature `process` | Safe resource-limit calls for the bounded same-binary Nix evaluation and conversation grouping helpers; no unsafe pre-exec hook. Put limits inside the freshly spawned helper before evaluation. | [Process API](https://docs.rs/rustix/latest/rustix/process/) |
| `tempfile` `3`; dev-only `proptest` `1` | Standard private temporary siblings for atomic native configuration writes and explicit exports; disposable stores and meaningful property tests for UID/identity, deadlines/timezones and hostile MIME/resource policy. Add a fuzz workspace only if justified by the parsing boundary. | [Tempfile](https://docs.rs/tempfile/3/tempfile/), [Proptest](https://docs.rs/proptest/latest/proptest/) |

Semver bands in this table are deliberate where a combined lock is not yet proven.
P01/P02 record exact working Cargo revisions/features and native hashes. A failed
gate is not permission to keep upgrading unrelated libraries. Rust 1.100 is the
declared lower bound, required by GPUI 0.3. The development compiler is
pinned through rust-overlay in flake.lock; Nix release builds use the overlay's
latest stable compiler, because Nixpkgs' own can be older than GPUI needs.

## Alternatives considered

- **Hylki**: useful product reference and evidence of the expected IMAP/SMTP/MIME
  building blocks. Its GTK/libadwaita/WebKit UI and application code are not the
  requested architecture. Do not copy its code, branding, private workarounds or
  AGPL source into this project. Current inspected manifest was 1.45.3.
- **Pimalaya/Himalaya email libraries**: valuable higher-level alternative, but v2
  has a substantial sans-I/O refactor and external auth/session components. This
  design chooses async-imap+lettre with a narrow engine instead of integrating a
  CLI, broker and two different async/config abstractions. Reconsider only with a
  concrete reduction in maintained code. [Upstream migration](https://docs.rs/crate/himalaya/latest/source/MIGRATION.md).
- **ONNX Runtime/ort, rust-bert/libtorch**: mature inference options, but bring a
  separate native ML runtime and packaging surface. Candle already exposes this
  exact architecture in Rust. No reason to ship an LLM runner for an NLI task.
- **GLiNER and Jev-style decoder models**: interesting evaluation candidates, not
  automatically better priority/deadline models. Do not use a hosted endpoint or
  import Python custom model code. See CLASSIFIER.md for the research comparison.
- **Calling `nix eval`, parsing with rnix alone, nix-rs-serde preview**: first needs
  host Nix/does not solve Flatpak; second parses syntax without Nix evaluation;
  third is another explicitly incomplete preview. Prefer the existing Snix bridge
  behind one boundary, subject to its size/compatibility gate.
- **Search engines**: the original literal-search FTS5-only decision is superseded
  by the user's fuzzy/multilingual semantic requirements. [SEARCH.md](SEARCH.md)
  compares existing engines and model APIs; LanceDB is the first unified probe,
  with Tantivy plus a vector library as the lean comparison. Tantivy 0.27 is adopted for lexical search, with `default-features = false` and only `mmap` and `lz4-compression`; [decision](SEARCH.md). MiniLM L12/Candle 0.11 plus USearch 2.26.6 is selected for semantic integration after the separate encoder and vector screens; combined app and lifecycle acceptance remains open. USearch defaults stay disabled (portable C++17 scalar backend), F16 cosine dimension 384, connectivity 32, build expansion 128 and search expansion 2048. SQLite remains canonical; do not implement a search
  engine or add a separate search daemon.
- **SQLx, SeaORM and external mail indexers**: the blocking SQLite owner and single
  application process remain sufficient for canonical mail/state persistence.

## License and supply-chain rules

Project-authored code starts GPL-3.0-only, compatible in intent with the selected
GPLv3 Snix evaluator; audit every exact dependency/license before distribution.
GPUI Kit and the exact GPUI/Blitz dependency graph, embedded icons/fonts and
model data all require license/notices review before distribution. An upstream
code license does not cover arbitrary test corpora or model weights. Preserve
applicable notices and source obligations; the project LICENSE covers our code.

Pin Git dependencies by full revision. Inspect duplicate GPUI families, native
`links` conflicts and runtime feature unification before upgrading. Do not carry
Aviary's vendored patches wholesale. Prefer published compatible releases or a
small demonstrated upstream fix with a documented removal condition.

## Compatibility findings

Pulp 0.22.3, reached through raster dependencies, emits assembly declarations
with an LLVM `\x01` symbol marker. Pinned Cranelift debug linking left
`libpulp_v0_22_3_st_b32s_0000000000000001` undefined. `.cargo/config.toml` selects
LLVM only for this package in dev/test; release already uses LLVM. This is a
build-backend exception, not a dependency fork or relaxed application safety rule.
A real raster test also identified `fearless_simd::Avx2::cvt_u32_f32x8` using
unsupported `llvm.x86.avx.cvtt.ps2dq.256`; the same scoped LLVM override is applied
to fearless_simd 0.4.1 and its Vello Common/CPU kernel instantiations. A fearless-only
override still aborts inside `vello_common::strip::render_impl`. Other packages
remain on Cranelift in debug/test. JPEG color conversion needs the same exception for
zune-jpeg, whose AVX2 path uses `llvm.x86.avx2.pmul.hr.sw`.


GPUI Kit 1.1.0 selects its matching GPUI family. Its published facade
compiles both Wayland and X11 support; removing transitive defaults would require
an upstream feature change. The application explicitly selects
`platform::linux(WindowingModes::WAYLAND)` and a `WindowingRequest::Windowed`
with no X11 display, and refuses missing Wayland sessions. Compiled X11 code is
not a runtime dependency on XWayland. Actual native-session acceptance remains a
P01 check, including `DISPLAY` unset and no XWayland server.

GPUI's Linux platform selects oo7's async-std backend. Enabling oo7's Tokio
backend simultaneously enables incompatible ashpd async-io/Tokio features. Select
one oo7 backend (async-std) rather than patching GPUI or weakening secret storage.
The private credential/OAuth fixtures must verify this boundary from our Tokio
mail runtime. This does not change mail transport or configuration to async-std.

[Aviary at b451c2f](https://github.com/Catvert/aviary/tree/b451c2fd5f045cfcf5a3f5a9bd3842a63774f68b) is a useful integration reference: it
uses Blitz/AnyRender CPU painting with GPUI images. Its local table/paint/font and
Stylo patches demonstrate limitations, not patches automatically needed here.
Test ordinary/nested email tables, malformed HTML, Unicode and dark media queries
against our exact pins. Published beta.8 is not a complete browser: script APIs,
full web compatibility and interactive forms are outside this passive reader.

Blitz uses Stylo 0.20/Taffy 0.14/Parley 0.11; GPUI's separate layout/font stack
need not share their Rust types. No DOM/font objects cross the rendering task
boundary. Do not assert origin isolation or CSP enforcement from browser APIs
that Blitz does not implement. The explicit provider and sanitizer policy is
specified in RENDERING.md.


`mimalloc` is the application's allocator. The tokenizer's word list is hundreds of thousands of small
allocations inside `tokenizers`, and glibc keeps their memory after the model is released: 465 MB idle
against 200 MB. `tokenizers` takes no allocator of ours, so the standard library's per-collection
`Allocator` cannot reach them.

Related mail and the attention classifier share Candle's BERT layers and the Hugging Face tokenizer.
`safetensors` finds the word table inside the model file, so that rows are read where they lie, and
`rayon` limits inference to two threads. Candle's own thread pool spins while it waits, which more than
doubles the cost of this small model: packages set `CANDLE_NUM_THREADS=1`. USearch keeps the vectors
searchable. If the quality of related mail needs a second stage, an existing local cross-encoder is the
next research option;
[upstream retrieve-and-rerank guidance](https://www.sbert.net/examples/sentence_transformer/applications/retrieve_rerank/README.html)
describes the standard two-stage approach. No new reranker is selected without
multilingual quality and combined CPU/memory measurements.
