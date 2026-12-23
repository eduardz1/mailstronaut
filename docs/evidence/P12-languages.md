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

## Translation (23 December 2026)

The models are OPUS-MT, one per direction, at pinned revisions and hashes in `nix/translations.json`.

- `cargo test -p mailstronaut-models translate` checks the choice of a route through English, cutting
  text into sentences, numbers and addresses that stay as they are, and which words belong to a link.
  With `MAILSTRONAUT_TRANSLATION_DIR` it also translates a French letter with the real model.
- `cargo test -p mailstronaut-render` checks that only text changes in a page, that folded quotations
  and hidden text are left alone, and that the original comes back.
- In a private native Wayland session with synthetic mail, a French tax message was translated to
  English, and to Italian through English. The table, link, button and dates kept their place.
  Emphasis is lost where the words changed order.
  ![French mail read in Italian](artifacts/p12-languages/italian.png)
- An English draft with bold words and a list became French, with both, and one Ctrl+Z brought the
  English back.
  ![A draft in French](artifacts/p12-languages/draft.png)

A message takes one to three seconds, and the first one a second more. Formal closing phrases come out
literally, through English even oddly: "l'espressione dei nostri illustri saluti".

## Assistants (23 December 2026)

- `cargo test -p mailstronaut assistant` checks, over a private store, that nothing is told unless it is
  allowed, search by words, sender, day and account without Junk, that reading leaves mail unread, that an
  answer is a draft with recipient, quotation and signature and nothing is queued, and that a change to a
  draft is left to the editor. The private session bus test carries a question and a refusal.
- In a private native Wayland session with synthetic mail, a client of the protocol talked to
  `mailstronaut mcp`: refused until it was allowed in Settings, then it searched, read a conversation of
  five messages and wrote an answer, which opened in the composer. A second call rewrote it there, and
  Ctrl+Z brought the first version back. Send put it in the outbox. That session has no outgoing server,
  so delivery was not part of this. With the window closed and the application in the background it still
  answered, and the draft opened the window.
  ![An answer written by an assistant](artifacts/p12-languages/assistant.png)

## Pictures of people (23 December 2026)

- `cargo test -p mailstronaut faces` checks that nobody is asked about and nothing kept unless the user
  wants pictures, that a kept answer is used without asking, that turning them off deletes them, and
  that anything but a picture is refused.
- `cargo test -p mailstronaut-mail faces -- --include-ignored` asks the public directory for one public
  address that has a picture and one that has none.
- In a private native Wayland session with synthetic mail, the switch in Settings filled the list and
  the open conversation. One picture came from the public directory; the ones below are drawings put
  where answers are kept. Turning the switch off brought the initials back and removed the folder.
  ![Pictures in the list and a conversation](artifacts/p12-languages/pictures.png)
