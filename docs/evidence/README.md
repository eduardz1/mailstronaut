# Evidence scope

The current architecture is GPUI Kit + Blitz, with native Wayland required.
`docs/PLAN.md` is the authoritative current roadmap.

Evidence from the previous UI/browser architecture records historical results at
its stated revision. Its screenshots, window interaction, renderer/privacy/theme,
accessibility and GUI package claims are **not** acceptance of the new stack.
Those checklist rows were reset or replaced rather than carried forward.

Sending, receiving and changing mail on the real accounts, recipient suggestions and `mailto:` links
are in [P05-live-accounts.md](P05-live-accounts.md).

Current explicit web-link and native picker/portal evidence is in
[P01-web-links.md](P01-web-links.md); it records its own acceptance limits.

The cached-original HTML connector and native viewport/modes
are recorded in [P01-cached-html.md](P01-cached-html.md). P01 remains open. The
preceding passive-resource syscall observations, retained viewport API and MIME
raster extraction are recorded in [P01-passive-viewport.md](P01-passive-viewport.md).

Retained configuration, storage, MIME, protocol, OAuth and credential tests remain
useful backend evidence. They must pass again with the new dependency graph;
backend proof alone does not establish GPUI or Blitz behavior. New foundation
results are recorded in `P01-gpui-blitz.md`, with precise limitations.

Current GPUI account/settings, encrypted password storage, explicit TLS/PEEK sync,
Seen and offline-restart results are in [P02-gpui-accounts.md](P02-gpui-accounts.md).

Native export/copy, guarded mutable reconciliation and the optional Home Manager
module are recorded in [P02-native-nix.md](P02-native-nix.md). Its module check uses
stubbed Home Manager plumbing; it does not claim complete generation activation.
The older P02 account UI walkthrough remains historical.

Editable native preferences, source ownership, guarded Save/Discard, time/timezone
controls and edit/restart/export/HM conflict behavior are recorded in
[P02-preferences.md](P02-preferences.md). Full generation activation and editable
account onboarding remain separate requirements.

Current GPUI mailbox List, passive selection, explicit confirmation, overlapping
flag/query/body work and canonical unread repaint results are in
[P06-gpui-mailbox.md](P06-gpui-mailbox.md). Earlier X11 mailbox walkthroughs remain
historical frontend evidence.

The current interface, HTML and plain-text reading, dark mail and downloads in progress
are recorded in [P06-daily-use.md](P06-daily-use.md). It supersedes the screenshots of
earlier layouts, and the fixed coordinates in their scripts.

The built-in local model, what it puts first and search by meaning are recorded in
[P09-on-device-model.md](P09-on-device-model.md). It supersedes the model folder, the
Related button and the opt-in described in earlier P06 and P09 records.
