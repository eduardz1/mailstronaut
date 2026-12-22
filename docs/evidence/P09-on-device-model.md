# What needs attention, and search by meaning, without setup

22 December 2026. One pinned sentence encoder now serves both features. The package brings
it along, so on NixOS there is nothing to download, choose or configure.

## Checks

| Check | Result |
| --- | --- |
| Walkthrough on synthetic mail from a real Dovecot, in private Wayland with the release build: [`meaning.sh`](../../experiments/p06-search/meaning.sh) | Two of four messages need attention, the library notice and the meeting do not. "reminder about doctoral school re-enrollment" lists the French notice, which has none of those words. Quotes find only the exact words. Nothing becomes read until it is opened. Without the model the app still works and Settings says what is missing. |
| Frozen corpus of 72 held-out messages (`tests/attention.rs`) | Rules alone: precision 0.95, recall 1.00. Rules and model: 1.00 and 0.98. |
| Frozen set of 18 harder messages | Rules alone: precision 0.50, recall 0.11. Rules and model: 0.69 and 1.00. |
| Rebuilding the classifier from the repository, `nix build .#attention-weights` | Identical to the committed weights, byte for byte. |
| A private copy of a large real mailbox, offline | Three unread messages were listed out of several hundred judged. All three did need something done; no promotion was listed. Nothing from that mailbox is kept here. |
| Memory on the synthetic mailboxes, release build | About 560 MB of its own with the model loaded, 200 MB a minute after its last use, and no CPU use when idle. Before mimalloc it stayed at 465 MB. |
| Same mailbox, first reading for search by meaning | About 5 messages a second with two low-priority threads (1.3 cores), newest first; well over an hour for tens of thousands. Mail already read is searchable meanwhile. |

![What needs attention](artifacts/p09-on-device/attention.png)

![Found by meaning](artifacts/p09-on-device/related.png)

## Found while using it, and fixed

- A header over a group without one was drawn on top of the next row. Both groups of a
  search now have a header, "Matches" and "Related".
- When no mail had all the words, every word was loosened: "bicycle tyre" found mail with a
  cycle and a type. Only a word that no mail contains is now taken for a typo.
- Mail of a few words was close to every short query. It is left to word search.

## Not established here

- Four of the 18 harder messages are still wrongly listed: three ask somebody else for an
  approval, one mentions a renewal that no longer applies.
- "Related" has no reliable way to know that nothing is related. A few weak suggestions
  below the real matches are to be expected; the frozen no-answer screen still fails.
- The Flatpak carries the model too, but has not been built or run with it.
