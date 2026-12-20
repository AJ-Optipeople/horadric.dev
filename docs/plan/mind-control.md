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
  screen, the Forge and the rest). During a guest's turn every tool call
  is refused by the gate.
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
saying the conversation now has several named people, that the host is
who owns the machine, and that only the host's turns can use tools.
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

- **A guest's turn is tool free.** While a guest's turn runs, every tool
  call is refused, two ways at once so neither is the only wall: a
  `PreToolUse` hook (which runs even for tools the host's settings
  allow, where `can_use_tool` does not) denies every call whose turn
  has a guest author, and the Folio denies every `can_use_tool` request
  in such a turn without showing it. Claude can only answer in words.
  Refused calls show on the pane as refused, so the host sees what was
  tried.
- **A guest answers nothing.** Asks, questions and plans are the host's
  alone; they show on the guest's screen so the guest knows what waits.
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
  control, so a teammate's turn is tool free the same way and "Can
  control this PC" stays off.

## Agents of their own

A later stage, asked for 2026-12-20. Each person in a shared session can
bring a Claude agent of their own into it, so people work together and
also have agents helping think about the problem.

**Whose machine, account and tools.** A person's agent runs on that
person's machine, on that person's Claude account, as a headless
`claude` like any Folio. A guest's agent never runs on the host's
machine and never touches the host's files: it is started in an empty
scratch folder on the guest's machine, and the host's machine sends it
nothing but the conversation it already sends that guest. The host's
own agent, if the host brings one, runs on the host's machine and
account as a second Folio beside the session. In the first version
every agent is tool free on its own machine too, since its input is a
conversation others wrote: for the guest, the host's transcript and
other guests' words are as untrusted as a guest's words are for the
host.

**What it sees.** The shared conversation as the person who brought it
sees it: every prompt and reply with its author, tool steps as their one
line summaries. Each time it is asked, its owner's machine sends it what
was said since it last spoke.

**Who it answers and when.** An agent speaks only when its owner asks it
to: its owner addresses it on their own pane, and its answer shows first
to its owner alone, as a draft. Its owner posts it into the session or
throws it away. An agent never answers another agent or anyone but its
owner by itself, so no two agents can talk each other into a loop, and
nothing an agent says reaches the session without a person choosing to
send it.

**Ordering and attribution.** A posted agent message is shown to
everyone at once, under its own mark: the owner's mark with an agent's
shape, named "Ana's agent". It does not start a turn of the main
session's Claude. It waits in the queue and reaches Claude with the next
person's prompt, named as it is shown (`Ana's agent: ...`), so only
people start turns. Posting also lets people say things to each other
without prompting Claude: a person's note travels the same way.

**Security.** An agent's posted message is its owner's message: a
guest's agent's words come in through `guest_gate` as the guest's, with
the guest's level, and the turn they ride in has that guest's rules. The
new exposure is where the conversation goes: a guest's agent sends the
shared transcript to the guest's own Claude account, not the host's.

**The smallest first version.** One agent per guest, on the guest's
machine, tool free, in a scratch folder. "Ask my agent" on the guest's
pane, its answer as a private draft, "Post" to send it to the session as
a note that rides with the next prompt. Nothing on the host's machine
changes but a new message type through the gate (`share_note`, text
only) and the agent's mark. The host's own agent comes after.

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
   the first share, one author a turn, the tool free guest turn (the
   `PreToolUse` hook and the Folio's deny), the `default` mode held while
   shared, revoke stopping the guest's turn, and the host's hooks
   checked to treat a guest's text as data.
3. **Several guests and presence.** Up to four guests a session, marks
   on the band, who is typing, levels changed live.
4. **The Folio drawn whole on the guest's stage.** The guest's pane
   draws from blocks, as the phone will (docs/plan/folio-portal.md,
   phase 1 wire), with cards, diffs and runes, rather than screen lines.
5. **Agents of their own**, the smallest version above, then the host's
   own agent.
6. **Project sharing**, if ever.

## Open questions for the human

1. May the host approve a single tool call during a guest's turn, or are
   guest turns tool free with no exceptions?
2. May a guest bring an agent into a session by default, given that the
   shared conversation then goes to the guest's own Claude account, or
   only when the host switches it on for that share?
3. Does a posted agent message wait for the next person's prompt to
   reach Claude, as planned, or may it start a turn of its own (tool
   free, like a guest's)?
4. May an agent's owner later give it tools on their own machine (say
   reading their own checkout of the same repository), or do agents stay
   tool free?
