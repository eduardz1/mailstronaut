# Search

There is one search field and no mode to choose. Messages that contain the words come first: Tantivy
finds them, also with typing mistakes. Below them, under **Related**, comes mail that is about the same
thing in other words or another language. Quotes, `from:` and `subject:` ask for exactly that, and get
nothing else.

- The model comes with the package (`MAILSTRONAUT_MODEL_DIR`), so there is nothing to install, choose
  or configure. The application never downloads it. Without it, search finds only words.
- It reads the newest mail first, in the background, on two low-priority threads: at most three
  overlapping windows of 128 tokens for each message, without links, style sheets and invisible padding.
- **It asks before it is busy for long.** A message takes 30 to 180 ms, so 100,000 of them take some hours. Mail
  of the last 30 days is always read. If more than 1,000 older messages wait once a mailbox was fetched, the
  inbox asks, with the time that the first ones suggest. Whenever more than two minutes of reading are
  left, a line at the bottom says how far it is until all is read, and can pause it, and Settings can start it at any time. The answer is in the mail database, as it is about
  the work on this computer. Search by words covers all mail in any case.
- It is loaded when there is something to read and released after a minute without work. Its word table,
  four fifths of the model, is read from the file where needed instead of being kept in memory.
- Vectors are kept in a private SQLite cache with a USearch graph, keyed by the hash of each original.
  Scope and filters are applied before the result limit, and an outdated vector is never a match.
- A similarity floor decides what counts as related. It is a judgement about usefulness, not a
  probability, because the model also finds something for subjects that no mail is about. That is why
  related mail is always labelled, always below real matches, and never mixed with them.

## Words

- Results come newest first: whole words, then beginnings of words. Typing mistakes are corrected only
  if neither finds anything, and only in words that no mail in the scope contains. A correctly spelled
  word should not bring back everything that merely resembles it.
- The account, the folder and the filters limit the search before its cap of 1,000 messages, so a large
  Archive cannot push mail in the inbox out of the results. The database checks them again on the
  message that is then opened.
- The filter for the sender looks for the text as typed in the name and address of From. The dates
  include both ends, in the configured time zone.
- Searching never marks mail as read.

## Why these libraries

**Tantivy** finds words. At 100,000 invented messages, 95 of 100 queries took at most 35 ms, with 133 MiB
of memory and 55 MiB on the disk. LanceDB could have held words and vectors in one place, but needed
about 500 more crates and 876 MiB.

**USearch** finds vectors. At 100,000 of them it needs a search expansion of 2048 to find what it should;
its default of 128 misses too much.

**MiniLM L12**, multilingual, turns text into vectors. On 24 queries that were
written before it was tried, the right message came first 22 times and among the first three every time.
Multilingual E5 and Potion failed the same test. `crates/mailstronaut-models/tests/encoder.rs` repeats it
with the installed model.

What it does badly is to find nothing: of twelve queries about subjects that no mail was about, four
still got a result at a floor of 0.371. The floor is 0.45 now, and that test was not repeated with it.
