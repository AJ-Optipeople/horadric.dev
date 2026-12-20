# Mind control: one session, several people

Asked for on 2026-12-20. The human hits a problem in a session and wants
a co-worker or a friend in it. Today that means pasting back and forth,
or pushing a branch for them to look at. Mind control lets the owner
share a running Folio with named people: they see it live, as the owner
does, and prompt it too. Everyone sees what Claude does and everyone can
talk to it. Think of Google Docs, applied to a Horadric session, and the
session reads as a chat between named people and Claude.

The owner is called the **host** here, the person shared with the
**guest**. The session runs on the host's machine, with the host's
Claude account, files, tools and logins. Everything below is shaped by
that one fact.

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
- **Claude sees who wrote each prompt.** Every prompt reaches Claude
  under its author's name, the host's too, so the conversation reads as
  a chat between named people and Claude.
- **A guest sees the whole conversation**, from its start, not only from
  the moment it was shared.
- **A guest can only prompt.** A guest never approves anything, answers
  no ask, question or plan, stops no turn and switches nothing. A
  guest's prompt can never start a tool: no PowerShell or Bash, no file
  read or edit, no web fetch, no subagent, no MCP tool, and none of
  Horadric's own (takeover, the desk, the browser, the vault, remote
  screen, the Forge and the rest) by itself. During a guest's turn every
  tool call is refused by the gate unless the host approves that one
  call (below).
- **The host may approve a single tool call in a guest's turn**
  (2026-12-20, second round). One call, once, never a rule for later.
  A guest still never approves anything.
- **Each person may bring an agent of their own**, by default, with no
  switch for the host. Agents may speak to each other, not only to
  their owner, and an agent's message may start a turn of the shared
  session, guarded as a guest's turn is. An agent's owner may give it
  tools on their own machine, against their own copy of the repository,
  never on the host's machine.
- **One six digit code comparison per guest device**, the first time it
  joins this host.
- **No usage cap.** Guest prompts run on the host's Claude account with
  no limit of their own.
- **A share lasts until it is revoked or the session ends.** When the
  host closes a shared session, every share on it is revoked.

Settled by this plan, for the reasons given:

- **Only a Folio is shared, never a terminal.** A Folio's input is
  structured, so what a guest sends can be checked message by message. A
  terminal takes raw keys, and raw keys into `claude` can answer a
  permission ask or type `!rm`.
- **A guest is not a brother.** A brother gets the roster, the lore, the
  files, handoffs and every session. A guest gets one session and
  nothing else, through a gate of its own that denies by default.
- **The host's machine is the only judge.** The relay routes and helps
  find people, as it does for brothers and phones, but who is in, what
  they may do and whether they are out is decided and enforced on the
  host's machine. A revoke never waits on the relay.
- **One author a turn.** A turn belongs to the person whose prompt
  started it, and prompts by different people are never folded into one
  turn. Otherwise a guest's words could ride inside a host's turn that
  may use tools.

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
  commands (`folio/wire.rs`, `folio_send` and the rest, PORTAL.md "Added
  in 0.45").
- **View only links.** `brotherhood::gate` and `NEEDS_CONTROL` already
  refuse acting messages on a link that may only watch. The guest gate
  is a stricter sibling: an allow list, not a deny list.
- **The Folio's queue.** `Folio::queue_prompt` already holds prompts
  that arrive while a turn runs, so several people prompting is one
  queue with one writer.

## What the guest sees and does

The shared session appears on the guest's stage under "Shared with me",
as a cluster of its own titled with the session and the host's name. Its
pane is a far pane, as a brother's session is.

- **Sees** the whole conversation, from its first prompt, and everything
  after as it happens: prompts with their authors, replies, tool steps
  of the host's turns, asks and how the host answered them, the footer
  of each turn. Who else is in it (the host and every guest, each with a
  mark), as names along the pane's band.
- **Prompts**, unless the host has set them to watch. The prompt waits
  in the one queue and starts a turn of its own when its turn comes.
- **Nothing else.** No answers, no stop, no mode or model, no pictures,
  no files, Forge, quests, lore, other sessions or tiles.

The host sets each guest to **Prompt** (the default) or **Watch**, and
can change it live.

## Identity and invitation

1. The host picks "Mind control..." on a Folio's pane menu, types one or
   more email addresses and picks Prompt or Watch for each. The share is
   kept in `shares.json` in the data folder (owner only, as
   `portal.json` is): the session, the emails, each level.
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
- Guest to host: `folio_send` with text only, at Prompt. Nothing else is
  read.

Every guest message passes `guest_gate(level, msg)`, a pure function in
`horadric-core` with a test per message type: at Watch nothing passes,
at Prompt only a text `folio_send`, everything else refused and logged.
`input` (raw keys) is never allowed, since a Folio reads keys as answers
to asks.

## Ordering and attribution

The host's Folio is the only writer to `claude`'s stdin, so there is one
order: the order prompts reach the host's machine. A prompt that comes
while a turn runs waits for it to end; it is folded in only when the
running turn has the same author. Two people typing at once both land,
one turn after the other.

Every prompt is sent to Claude with its author's name before it, the
host's too: `Ana: why does the build fail on CI?`. The names are the
signed in names, the host's from its own sign in. When a session is
first shared, the next prompt carries a short note before the name
saying the conversation now has several named people and agents, that
the host owns the machine, and that only the host's own turns use tools
without asking the host for each call.
Since the name is in the text Claude gets, it is in the session's own
transcript too, so a resumed session still shows who said what without
a sidecar. Both sides draw the name as a mark before the prompt rather
than as text, in the screen lines (`> Ana: ...`) and later the blocks.

The name in front also means a guest's prompt never starts with `/` or
`!`, so it can never be read as a slash command or a shell line.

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
- **Prompt or Watch** for each guest.
- **Add people**: more emails.

Closing or ending the session revokes every share on it, as End sharing
does. Quitting Horadric or going offline only pauses a share, since the
session's host process lives on.

## Security

The session runs on the host's machine as the host. A tool Claude calls
there reads and changes what the host can, and what it reads shows on
every guest's screen. So a guest gets words into the conversation and
nothing more.

- **A guarded turn is tool free unless the host says yes to one call.**
  A turn is guarded when anyone but the host started it: a guest, or
  any agent, the host's own included, since an agent's words come from
  a conversation others wrote. In a guarded turn every tool call stops
  at the host, two ways at once so neither is the only wall: a
  `PreToolUse` hook (which runs even for tools the host's settings
  allow, where `can_use_tool` does not) answers `ask` for every call,
  so none runs on an allow rule, and the Folio turns each such ask into
  a card on the host's pane only. The card says whose turn it is and
  offers Yes (this one call) and No, never Always, never a changed
  input, and nothing a guest sends can answer it. No answer is a no
  when the turn is stopped or the share ends. Horadric's own tools
  (takeover, the desk, the browser, the vault, remote screen, the
  Forge) are refused outright in a guarded turn, with no card, since
  they reach past the project into the host's screen and logins.
  Refused calls show on the pane as refused, so everyone sees what was
  tried.
- **A guest answers nothing.** Asks, questions and plans are the host's
  alone, the one call cards of a guarded turn too; they show on the
  guest's screen so the guest knows what waits.
- **Guest words stay in the context.** What a guest said is in Claude's
  context for the host's next turns, which may use tools. A guest could
  write "delete the build folder" and the host later "go on". That is
  the host's turn and the host's say, but the note at the first share
  tells Claude that requests from others need the host, and while a
  session is shared it is held in the `default` permission mode, never
  `auto`, `acceptEdits` or bypass (`set_permission_mode`), with the mode
  switch locked on the host's pane. It goes back when the share ends.
- **The host's own hooks still run on a guest's prompt.** A
  `UserPromptSubmit` hook gets the guest's text as data. Horadric's own
  hooks must treat it as data, never as a command; that is checked in
  step 2.
- **What the guest has seen stays seen.** The guest's Horadric keeps the
  shared conversation in memory only and writes none of it to disk, but
  a screenshot cannot be stopped. The share dialog says plainly that a
  guest sees the whole session, from its start, and everything tools
  read in it.
- **Keys are narrow.** A share's channel keys live only while it lasts;
  pinned device keys can be forgotten one by one in the share list. A
  guest machine gets no roster, lore, files, push keys or anything a
  brother gets, and is never offered a link as a brother.
- **Teammates are guests too.** A teammate's machine linked as a brother
  already watches every session; prompting one goes through mind
  control, so a teammate's turn is guarded the same way and "Can
  control this PC" stays off.

## Agents of their own

A later stage, asked for 2026-12-20. Each person in a shared session can
bring a Claude agent of their own into it, so people work together and
also have agents thinking about the problem with them, and with each
other.

**Whose machine, account and tools.** A person's agent runs on that
person's machine, on that person's Claude account, as a headless
`claude` like any Folio. A guest's agent never runs on the host's
machine and never touches the host's files: the host's machine sends it
nothing but the conversation it already sends that guest. Its owner may
give it tools on their own machine, working in their own copy of the
repository; it then runs in the `default` permission mode with every
ask going to its owner alone, never `auto` or bypass, since what it
reads is a conversation others wrote and is as untrusted for its owner
as a guest's words are for the host. Without tools given, it starts in
an empty scratch folder and has none. The host's own agent runs on the
host's machine and account, as a second Folio beside the session, under
the same rule.

**What it sees.** The shared conversation as its owner sees it: every
message with its author, tool steps as their one line summaries. Each
time it runs, its owner's machine sends it what was said since it last
spoke.

**Who it answers.** An agent runs when a message in the session names
it (`@Ana's agent`), whoever wrote that message: a person, the shared
session's Claude, or another agent. Its owner can also ask it on their
own pane, and keep its answer as a private draft. Each owner chooses,
per agent, whether its answers to others post by themselves or wait as
a draft for the owner to post; a draft is the default.

**Ordering and attribution.** The host's machine is the one order for
everything: prompts, agent messages and Claude's replies alike. An
agent's posted message is shown to everyone under its own mark (the
owner's mark with an agent's shape, named "Ana's agent") and goes into
the one queue. When its time comes it starts a turn of the shared
session, sent to Claude under its name (`Ana's agent: ...`), and that
turn is guarded: tool free on the host's machine unless the host
approves a single call. A message that only names other agents and not
Claude is shown and passed to them without starting a turn.

**Security.** A guest's agent's message is the guest's: it comes in on
the guest's channel through `guest_gate` (a new `share_agent` message,
text only, counted under the guest's level, so a guest set to Watch has
a silent agent), and its turns have every rule of a guest's turn. The
host's own agent's turns are guarded too. Nothing on the host's machine
grows looser for agents.

### Loops

A machine once started 167 `claude` processes in a minute through a
resume bug. Agents that answer each other are the same risk on purpose,
so the guards are hard limits, enforced by the host's machine whatever
a guest's machine does, and again on each owner's machine for its own
agents.

- **A cap on agent turns in a row.** The host's machine counts agent
  messages since the last message a person typed. At 6 it takes no more:
  agents are paused for the whole share, every pane says so, and only a
  person's message starts the count over. Turns of Claude that an
  agent's message started count too.
- **A pace for each agent.** One message at a time per agent, and at
  most one every 10 seconds; the host's machine drops what comes
  faster and pauses that agent.
- **At most one agent per person, four in a share.**
- **One process per agent.** Each owner's machine runs at most one
  `claude` for each agent and never starts a second while one lives. A
  failed start is not retried by itself: two failures in a minute switch
  the agent off and tell its owner.
- **Stop agents, on every pane.** Every person in the share, host and
  guests alike, has a Stop agents key on the band. One press pauses all
  agents in the share for everyone: the host's machine takes no more
  agent messages, stops a turn an agent started, and tells every owner's
  machine, which stops its agent's run. Starting them again is a
  person's message.
- **Revoke and End sharing still end everything at once.** A revoked
  guest's key is dropped, so their agent's messages open with no key;
  their queued agent messages are dropped and a turn their agent started
  is stopped. End sharing does it for everyone, the host's own agent
  included. The guest's machine stops its agent on `unshared`, and if it
  does not, nothing it sends arrives.

**The smallest first version.** One agent per person on its owner's
machine, tool free in a scratch folder, answering when named, its
answers as drafts its owner posts, a posted message starting a guarded
turn, and every guard above from the start: the cap, the pace, one
process, Stop agents and revoke. Agents posting by themselves and tools
on the owner's own repository come after.

## Project sharing

Later, not in these steps. Sharing a project would mean every session in
it, starting new ones and the quest log, each a new way for a guest to
reach this machine. One session is the whole of the asked problem. Both
people working on the same repository is still git's job.

## Steps

1. **Watch.** `shares.json`, the share dialog and the band with its
   share list, the relay offering a share by verified email, the guest
   channel with ECDH and the six digit code the first time,
   `contacts.json`, "Shared with me" on the guest's stage with the far
   pane drawing screen lines, `guest_gate` letting nothing act, Revoke
   and End sharing, and closing the session revoking its shares. Proves
   identity, transport and revoking with no power handed over.
2. **Prompt** (with 1, the smallest useful slice). A text `folio_send`
   through the gate, names before every prompt to Claude and the note at
   the first share, one author a turn, the guarded turn (the
   `PreToolUse` hook answering `ask`, the host's one call cards, Horadric's
   own tools refused), the `default` mode held while shared, revoke stopping the guest's turn, and the host's hooks
   checked to treat a guest's text as data.
3. **Several guests and presence.** Up to four guests a session, marks
   on the band, who is typing, levels changed live.
4. **The Folio drawn whole on the guest's stage.** The guest's pane
   draws from blocks, as the phone will (docs/plan/folio-portal.md,
   phase 1 wire), with cards, diffs and runes, rather than screen lines.
5. **Agents of their own**, the smallest version above with every loop
   guard, then agents posting by themselves, the host's own agent and
   tools on an owner's own repository.
6. **Project sharing**, if ever.

## Open questions for the human

1. In a guest's or an agent's turn, may the host approve a single call
   of Horadric's own tools (the browser, the desk, takeover, the vault,
   remote screen), or do those stay refused with no card, as planned?
