# A Folio on the phone

Asked for on 2026-12-03: the Town Portal page shows a Folio as the desktop
does, cards and all, and drives it with the Folio's own controls. Today
(0.39) a Folio reaches the phone as a terminal would: plain screen lines,
answered with keys. That stays for older pages. The protocol is
[PORTAL.md](../PORTAL.md), "Added in 0.45: a Folio as blocks"; the PC
side and the page are built against it in parallel.

## Decided

Settled by the human on 2026-12-03, not to be reopened:

- **The page takes the desktop Folio look whole**: the `--hd-*` tokens of
  `horadric-core/src/forge/html.rs` (`LOOK`), the project's accent per
  session, Segoe UI Variable and Cascadia Mono. So `sessions` and
  `projects` carry `accent`.
- **Full control from the phone when control is allowed**: allow, always
  allow, deny with a reason, answer questions (picks and own words),
  approve a plan or keep planning, send, stop the turn.
- **Pictures go straight into the prompt** as image blocks, never saved
  as files (the 0.24 `attach` saved them).
- **The Folio view replaces the `<pre>` screen** for Folio sessions.
  `screen` keeps flowing to pages that did not ask for blocks.
- **Runes come later** (phase 3), and honour reduce motion.
- **Additive and versioned**: the new page works against an older PC
  and the reverse; every sealed frame stays under 1 MB.
- **Inbox first, not terminal**: the page still lands on the inbox, whose
  cards answer by `ask` keys as now; a Folio opens from it into the Folio
  view, never the terminal screen.

Why blocks rather than richer screen lines: the desktop already holds
the conversation as `Block`s with every line it draws worked out
(`folio_look`), so sending those parts lets the page draw the same cards
without a second copy of the rules in JavaScript, and lets an answer name
its request id instead of guessing from keys.

## Phases

### 0. The protocol (done 2026-12-03)

The section in PORTAL.md. Message shapes, block JSON, caps, the hello
handshake, resync.

### 1. The PC side (done 2026-12-03, but for thumbnails)

The JSON, the diff and the commands are `horadric-core/src/folio/wire.rs`,
the lines `folio/look.rs`; serving is `serving.rs` (`Serve::folio`,
`Serve::folio_act`), the UI side `horadric-ui/src/folio/afar.rs` (`view`,
`act`). Not yet tried against a page through a relay.

In this repo, alongside `horadric-core/src/folio/afar.rs` (the 0.39
screen rules) and `horadric-ui/src/folio/afar.rs` (what each Folio
keeps for viewers elsewhere).

- `blocks(f: &Folio) -> Vec<Value>` in core: each `Block` to its JSON
  with the caps of PORTAL.md, and the state fields. Pure, so tested: one
  test per block type, one for each cut, one that a long conversation's
  first message fits 256 KB. The pre-rendered lines come from
  `horadric-ui/src/folio_look.rs` (`run_summary`, `step_line`,
  `footer_line`, `ask_title`, `thinking_line`); move the ones needed into
  core (they are pure) rather than building the JSON in the UI crate.
- The diff: per phone and watched Folio, the fingerprint of each block
  as last sent, `first`, and `seq`. Lives where `screen` dedupe does now
  (`serving.rs`, the watch loop near `serve.screen`), as a sibling path
  taken when the client said `folio` in hello and the session is a Folio.
  Splitting over 512 KB, `folio_more`, `folio_sync`.
- Hello: read `folio` from the phone's hello into the client, answer
  `folio: 1` from `Serve::hello` (only to phones).
- `accent` on `sessions` and `projects` entries (`portal_sessions`,
  the projects message in `portaling.rs`), from the project's colour.
- The five commands: parse in `serving.rs` like `input`, add them to
  `NEEDS_CONTROL` in `brotherhood.rs`, carry them out in the UI crate
  next to `folio::afar::typed` with `Folio::reply`, `answer_question`,
  `approve_plan` / `keep_planning`, `queue_prompt` with `ImageData`
  (checked with `image_type`), and the host's `interrupt`. Answer
  `folio_done` or `error`.
- Thumbnails for `images` may wait: send `thumb: null` first, WIC
  thumbnails after.

Check with `cargo check -p horadric-core -p horadric-ui`, the new
tests, and a dev instance through a local relay with the page.

### 2. The page

In `../horadric.portal/public`, split so workers do not collide:

- `folio.js`: the model. Holds each watched Folio's block array, applies
  `folio` messages (`len`, `first`, `i`), notices gaps and sends
  `folio_sync`, asks `folio_more` on scrolling to the top, and sends the
  five commands.
- `folio-cards.js`: draws each block type as the desktop card does:
  markdown for replies and plans, the run line with steps unfolding,
  the ask, question and plan cards with their buttons, the footer, the
  composer with the picture picker (shrink to JPEG 1568 px, at most 4,
  under 700 KB) and the state strip (busy, status, todos, context,
  queued).
- `style.css`: the `--hd-*` tokens and the Folio look, accent per
  session from `accent`.
- `app.js`, `index.html`, `sw.js`: `folio: 1` in hello, the Folio view in
  place of the screen when both agreed and the session is a Folio,
  `accent` read, the new files in the shell and `CACHE` bumped.

Test against a fake PC that serves `folio` messages, then a dev
instance through a local relay. Deploy only when the human says.

### 3. Later

- Runes for a working Folio, honouring `prefers-reduced-motion`.
- The inbox shows Folio state (the waiting card drawn from the block,
  the busy line) rather than only `ask`.
- A step's whole output on demand.
- The mode and model strip: switching both from the phone.
- Diffs of an edit inside its step and its ask, and changing an edit
  before allowing it (`Reply::Change`).

## Left

Phase 2, thumbnails for `images` (phase 1 sends `thumb: null`), and
trying phase 1 against the page through a local relay.
