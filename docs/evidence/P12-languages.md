# P12 — Several languages

## Spelling (23 December 2026)

- `cargo test -p mailstronaut-spelling` checks language per paragraph, two variants of one
  language, a language without a dictionary, addresses, quotations, names, both apostrophes,
  added words after a restart, ISO 8859-1 dictionaries and one dictionary under two names.
- `installed_dictionaries_read_real_sentences` (ignored in the ordinary run) reads the
  dictionaries of this computer: `en_GB`, `en_US`, `fr-toutesvariantes`, `it_IT`. It marks
  `dossié`, `Cordialment`, `perchè` and `recieve` in a message in three languages, and nothing else.
- In a private native Wayland session with synthetic mail: the same mistakes were underlined
  while typing, a right click corrected `réponce` to `réponse`, American English was switched off
  and saved to `config.nix`, after which `color` was marked, and `gpui` was added to `words.txt`.
  ![Corrections](artifacts/p12-languages/spelling.png)

A word that ends exactly at the cursor is not marked, which is the Kit's rule for a word still being
typed. It also applies to the last word of a subject the cursor has left.
