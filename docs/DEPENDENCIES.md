# Libraries

Versions are in the root `Cargo.toml` and `Cargo.lock`; this says what each is for. Use one of these before
writing something new, and do not write our own MIME, TLS, OAuth, HTML engine, Nix evaluator or model.

| For | Library | Worth knowing |
| --- | --- | --- |
| Interface | `gpui-kit` | Brings its own GPUI, icons and theme. Import GPUI through it, or two versions meet. Built without its JavaScript. It compiles X11 in, but Mailstronaut only asks for Wayland. The packages carry one small correction of it ([third-party](../third-party/README.md)). |
| | `jiff` | The date fields of Kit use it; `civil.rs` converts. |
| Drawing mail | `blitz-dom`, `-html`, `-paint`, `-traits`, `parley` | Layout, without network, SVG or forms. One version for all ([RENDERING.md](RENDERING.md)). |
| | `anyrender`, `anyrender_vello_cpu`, `peniko` | Paints on the CPU. `night.rs` changes colours in between. |
| | `ammonia` | Keeps what is harmless in HTML. It is not the only protection: the renderer cannot load anything. |
| | `image`, `resvg` | Decodes pictures in mail; draws the logos of companies. SVG in mail is not drawn. |
| Reading mail | `mail-parser` | MIME and all character sets. |
| | `mail-threading` | Groups conversations by the headers, in a child process, as it recurses. |
| | `calcard` | Invitations. By the authors of `mail-parser`. |
| | `linkify`, `encoding_rs` | Web addresses in plain text; character sets. |
| Connections | `async-imap`, `tokio-rustls`, `rustls-native-certs` | IMAP over a connection that we secured. No option to accept a bad certificate. |
| | `lettre`, `mime_guess` | Writes and sends messages; the type of an attached file from its name. |
| | `oauth2`, `reqwest`, `hyper` | Signing in at Google: the exchange, the requests, and the page the browser comes back to. |
| | `hickory-resolver` | The records in which companies name their logo. The standard library only finds addresses. |
| The desktop | `oo7`, `secrecy` | The keyring, also in Flatpak. GPUI uses its `async-std` part, so we have to as well. |
| | `ashpd`, `zbus` | Portals and the session bus. `ashpd` runs on `async-io`, as in GPUI; both kinds at once do not work. |
| | `rmcp`, `schemars` | The server for assistants. |
| Storage | `rusqlite` | The database, compiled in. |
| | `tantivy`, `usearch` | The index of words and the one of meanings ([SEARCH.md](SEARCH.md)). |
| | `tempfile`, `sha2`, `directories`, `uuid` | Files that are complete or not there; names for them. |
| Models | `candle-*`, `tokenizers`, `safetensors`, `rayon` | Runs the models on the CPU. Its own threads spin while they wait, so the package sets `CANDLE_NUM_THREADS=1` and `rayon` has two. |
| | `whatlang`, `spellbook`, `strsim` | Which language a text is in; spelling with Hunspell dictionaries; how alike two words are. |
| Editing | `helix-core`, `helix-stdx` | The motions, selections and changes of Helix itself. It has no release on crates.io, so a revision is pinned. Its loader wants a list of languages, which is empty in the packages. |
| | `modalkit` | The keys, operators and registers of Vim, by the author of the Matrix client `iamb`. It leaves indenting, paragraphs and some objects to us (`mailstronaut-modal/src/vim/`). Its minor versions change its interface, so one is pinned. |
| Configuration | `snix-serde`, `serde` | Evaluates Nix without Nix being installed. It has no release, so a revision is pinned, and its source kept in `third-party/`. |
| | `rustix`, `wait-timeout` | Limits for the child processes. |
| Time | `chrono`, `chrono-tz`, `iana-time-zone` | Reminders and deadlines. |
| Memory | `mimalloc` | The word lists of the models are hundreds of thousands of small pieces. With the allocator of glibc their memory is not given back: 465 MB when idle, instead of 200 MB. Without huge pages (`no_thp`), which took 75 MiB more and made no frame faster. What is freed goes back after a second, and only while something else is done; the packages set `MIMALLOC_PURGE_DELAY=100` for a tenth of that, which keeps 40 MiB less after the start. |

`log` is limited to `info` when compiling, because the protocol traces of `async-imap` contain passwords.

## Not used, and why

- **WebKit or another browser engine:** Rust only, and far more than a passive page needs.
- **ONNX Runtime, libtorch, a server for language models:** Candle already runs these small models in Rust.
- **The `vim` crate of Zed:** it works on the editor of Zed and brings that along, with its language servers
  and its workspace. Its Helix mode is also written anew there, and is not the engine of Helix.
- **`nix eval`:** it is not there in Flatpak, or for people without Nix.
- **SQLx or an external mail indexer:** one process and one thread own the database.
- **The libraries of Himalaya:** higher level, but with their own idea of configuration and sign-in.

## Updating

- Update the GPUI family together, the Blitz family together, and `candle-*` together.
- A new `Cargo.lock` needs a new `cargoHash` ([DELIVERY.md](DELIVERY.md#building)).
- Look for a second version of `gpui`, `rustls` or `ashpd` in `cargo tree --duplicates`.
- `.cargo/config.toml` says which crates need LLVM in debug builds, and why. See whether that is still so.

## Licences

Mailstronaut is under the GPL version 3, as Snix requires it. Both packages carry the licences
of what they contain:

- `share/licenses/…/LICENSE` is the licence of Mailstronaut, and `CRATES` those of all crates that are
  linked into it, with the C code and the icons they bring along. `nix/licences.py` writes `CRATES` from
  the lists of dependencies, so it is always up to date. The build stops at a crate whose licence is not
  known to go with the GPL: read that licence before adding it to the list in the script.
- The model that comes with the application has its `LICENSE` in its own folder. A translation model
  names its authors and licence in `model.json`.
