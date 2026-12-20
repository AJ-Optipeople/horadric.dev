# Mind control: one session, two people

Asked for on 2026-12-20. The human hits a problem in a session and wants
a co-worker or a friend in it. Today that means pasting back and forth,
or pushing a branch for them to look at. Mind control lets the owner
share a running Folio with named people: they see it live, as the owner
does, and prompt it too. Both see what Claude does and both can steer
it. Think of Google Docs, applied to a Horadric session.

The owner is called the **host** here, the person shared with the
**guest**. The guest's prompts run on the host's machine, with the
host's Claude account, files, tools and logins. Everything below is
shaped by that one fact.

## Decided

Settled by the human on 2026-12-20, not to be reopened:

- **Like Google Docs.** The host shares a session with people, sees who
  is in it, and takes anyone out again.
- **Security is the top constraint.** Where convenience and safety pull
  apart, safety wins.
- **Only a signed in Horadric user can join.** A guest runs Horadric and
  is signed in to it.
- **Shared with specific people, by email.** No open link that works
  for whoever holds it.
- **Revoking is one obvious action and takes effect at once**, also for
  a guest connected right now.

Settled by this plan, for the reasons given:

- **Only a Folio is shared, never a terminal.** A Folio's input is
  structured (a prompt, an answer to an ask, a stop), so what a guest may
  send can be checked message by message. A terminal takes raw keys, and
  raw keys into `claude` can answer a permission ask or type `!rm`.
- **A guest is not a brother.** A brother gets the roster, the lore, the
  files, handoffs and every session. A guest gets one session and
  nothing else, through a gate of its own that denies by default.
- **The host's machine is the only judge.** The relay routes and helps
  find people, as it does for brothers and phones, but who is in, what
  they may do and whether they are out is decided and enforced on the
  host's machine. A revoke never waits on the relay.

## What exists to build on

- **The login.** Horadric signs in with WorkOS AuthKit (Google, GitHub,
  Microsoft, email link, passkeys). The relay checks each machine's
  access token and knows its user id and email (`horadric_core::workos`,
  `User { id, email }`). This is the account system; nothing new is
  needed. It already groups a WorkOS organization's people as teammates
  (`team.rs`, PORTAL.md "Teams").
- **The relay and its crypto** (`horadric-link`, PORTAL.md "The relay",
  "Protocol v3: joining a brother"). A machine dials `/pc` with its
  token; two machines are linked over channels the relay opens; each
  pair agrees a key by ECDH P-256 and seals every frame with AES-GCM;
  the relay can drop and replay but not read or forge. Joining binds the
  link to who is at each end (`joining.rs`,
  `a_link_is_bound_to_who_is_at_each_end`), and a six digit code both
  humans compare is what defeats a relay in the middle (lore #431: a
  login only finds devices, it is never what they trust). The `s` and
  `n` replay guard of PORTAL.md "Encryption" applies as is.
- **A Folio served afar.** A brother or phone already watches and drives
  a Folio: as screen lines (PORTAL.md "Added in 0.39"), drawn in a far
  pane on the stage (`Console::far`), and as blocks with structured
  commands (`folio/wire.rs`, `folio_send`, `folio_answer`,
  `folio_stop` and the rest, PORTAL.md "Added in 0.45").
- **View only links.** `brotherhood::gate` and `NEEDS_CONTROL` already
  refuse acting messages on a link that may only watch. The guest gate
  is a stricter sibling: an allow list, not a deny list.
- **The Folio's queue.** `Folio::queue_prompt` already folds a prompt
  sent mid turn into the next one, so two people prompting is one queue
  with one writer.

## What the guest sees and does

The shared session appears on the guest's stage under "Shared with me",
as a cluster of its own titled with the session and the host's name. Its
pane is a far pane, as a brother's session is.

- **Sees** the conversation as it happens: prompts, replies, tool steps,
  asks and who answered them, the footer of each turn. Who else is in it
  (the host and every guest, each with a mark), as names along the
  pane's band.
- **Prompts**, with the host's leave (see levels below). The prompt goes
  into the one queue and is sent when the running turn ends, or folded
  in, as the host's own would be.
- **Does not** answer tool asks, questions or plans, start or resume
  sessions, see files, the Forge, quests, lore, other sessions or the
  host's tiles, or attach pictures, until later steps say otherwise.

Each guest has a level, set by the host and changed live:

- **Watch**: sees, cannot send.
- **Prompt** (the default): sees and sends prompts, and stops a turn it
  started itself.
- **Drive** (a later step, and an open question): also answers asks and
  stops any turn.

## Identity and invitation

1. The host picks "Mind control..." on a Folio's pane menu, types one or
   more email addresses and a level. The share is kept in `shares.json`
   in the data folder (owner only, as `portal.json` is): the session, the
   emails, each level.
2. The host's machine tells the relay, on its link, which emails this
   share names. The relay keeps it in memory only, as it keeps
   everything; the host says it again on every reconnect.
3. When a machine signed in as one of those emails, with its email
   verified by WorkOS, is on the relay, the relay offers it the share:
   the host's name, the session's title. The guest's Horadric shows it
   as a quiet notice and under "Shared with me". Nothing is opened yet.
4. The guest clicks Join. The two machines agree a key by ECDH over a
   channel the relay opens, as joining a brother does, bound to both
   ends' ids and keys.
5. **The first time a guest device joins this host**, both screens show
   the same six digit code, worked out from the handshake, and the host
   lets it in only after the guest has read it back over a call or a
   chat. After that the device's key is pinned to that email on the
   host's machine (`contacts.json`), and later shares to the same person
   on the same device need no code. Without this step the relay alone
   would decide who someone is: a relay, or anyone who takes it over,
   could hand the host an impostor under a real address.
6. The host sees "Ana is in" and the guest's mark joins the band.

The email is the address the share is made to; the pinned key is what
is trusted. A known guest on a new device is a new device: code again.

## Transport

The relay's `/pc` link, a new kind of channel beside brothers and
phones, sealed with the key from step 4. The relay learns that two
machines share something, never what. What crosses:

- Host to guest: the Folio as screen lines (step 1), later as blocks;
  the band (who is in, each level); `unshared`.
- Guest to host: `folio_send` with text only, `folio_stop` for its own
  turn, and at Drive the answer messages. Nothing else is read.

Every guest message passes `guest_gate(level, msg)`, a pure function in
`horadric-core` with a test per message type: an allow list by level,
everything else refused and logged. `input` (raw keys) is never allowed,
since a Folio reads keys as answers to asks.

## Ordering and attribution

The host's Folio is the only writer to `claude`'s stdin, so there is one
order: the order prompts reach the host's machine. Two people typing at
once both land, one after the other, as queued prompts do today.

`Block::Prompt` gains an author: none for the host, else the guest's
name and mark. Both sides draw it ("Ana" before the prompt, in her
mark), in the screen lines (`> Ana: ...`) and later in the blocks.
`claude` itself does not record who spoke, so the authors are kept in a
sidecar beside the session (by prompt order), so a resumed session still
shows who said what. Whether Claude is told who wrote a prompt is an
open question.

Each turn also has an author: the author of the prompt that started it.
The rules for tools below hang on that.

## The host's controls

On the pane's band, always visible while a session is shared: the marks
of everyone in it and a share badge. Clicking it opens the share list.

- **Revoke** beside each guest: one click, no confirm. On the host's
  machine, at once and before anything else: the guest's channel key is
  dropped, so its next frame opens with no key and is thrown away; the
  channel is closed; the guest's queued prompts not yet sent are
  dropped; a turn the guest started is stopped (the Folio's interrupt);
  the email leaves the share. The guest's pane says the host ended it.
  The relay is told after, and nothing depends on it hearing.
- **End sharing**: the same for everyone, and the badge goes.
- **The level** of each guest: Watch, Prompt, later Drive.
- **Add people**: more emails.

A share also ends when the host closes or ends the session. Quitting
Horadric or going offline only pauses it.

## Security

A guest's prompt is code run on the host's machine as the host. Claude
does what it is asked with the host's tools, reads what the host can
read, and whatever it reads shows on the guest's screen. Prompt rights
are much closer to a login than to a chat. So:

- **The host answers every ask.** In steps 1 to 3 a guest never answers
  a permission ask, a question or a plan. The ask shows on both screens
  so the guest knows what waits.
- **No auto while shared.** While any guest has Prompt, the session is
  held in the `default` permission mode, never `auto`, `acceptEdits` or
  bypass (`set_permission_mode`, `Folio::permission_mode`), and the mode
  switch is locked on the host's pane. It goes back when the share ends.
- **A guest's turn is guarded.** During a turn a guest started, a
  `PreToolUse` hook (which runs even for tools the host's settings
  allow, where `can_use_tool` does not) sends to the host's ask every
  tool call but a read inside the project folder: edits, Bash, web
  fetches, reads outside the folder. Horadric's own MCP tools are denied
  outright in a guest's turn: the browser (it carries the host's
  logins), the desk, takeover, remote screen, the vault and the Forge.
- **What the guest has seen stays seen.** The guest's Horadric keeps the
  shared conversation in memory only and writes none of it to disk, but
  a screenshot cannot be stopped. The share dialog says plainly that a
  guest sees everything in the session from the moment they join, and
  what tools read.
- **The host's account pays.** Guest turns use the host's Claude usage.
- **Keys are narrow and short.** A share's channel keys live only while
  it runs; pinned device keys can be forgotten one by one in the share
  list. A guest machine gets no roster, lore, files, push keys or
  anything a brother gets, and is never offered a link as a brother.
- **Teammates are guests too.** A teammate's machine linked as a brother
  already watches every session; sharing one with prompt rights goes
  through mind control, so a teammate's prompt is guarded the same way
  and "Can control this PC" stays off.

## Project sharing

Later, not in these steps. Sharing a project would mean every session in
it, starting new ones and the quest log, each a new way for a guest to
run things here. One session is the whole of the asked problem. Both
people working on the same repository is still git's job.

## Steps

1. **Watch.** `shares.json`, the share dialog and the band with its
   share list, the relay offering a share by verified email, the guest
   channel with ECDH and the six digit code the first time,
   `contacts.json`, "Shared with me" on the guest's stage with the far
   pane drawing screen lines, `guest_gate` allowing nothing to act, and
   Revoke and End sharing. Proves identity, transport and revoking with
   no power handed over.
2. **Prompt** (with 1, the smallest useful slice). `folio_send` and the
   guest's own `folio_stop` through the gate, the author on
   `Block::Prompt` and its sidecar, turn authors, the forced `default`
   mode while shared, the `PreToolUse` guard and the MCP deny in a
   guest's turn, revoke stopping the guest's turn.
3. **Several guests and presence.** Up to four guests a session, marks
   on the band, who is typing, levels changed live.
4. **The Folio drawn whole on the guest's stage.** The guest's pane
   draws from blocks, as the phone will (docs/plan/folio-portal.md,
   phase 1 wire), with cards, diffs and runes, rather than screen lines.
5. **Drive**, if the human wants it: answering asks and stopping any
   turn, behind the same gate.
6. **Project sharing**, if ever.

## Open questions for the human

1. Does Claude see who wrote each prompt (the guest's name before it),
   or only the people do?
2. Does a guest see the conversation from its start, or only from the
   moment it was shared?
3. May a guest ever be given Drive (answering tool asks, which runs
   things on your machine), or are asks always yours?
4. Is one six digit code comparison per guest device the right price
   for not trusting the relay with who someone is?
5. Guest prompts spend your Claude usage: a cap per share, or none?
6. Does a share last until revoked, as in Docs, or end by itself after a
   day without use?
