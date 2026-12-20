# The bot: an always-on Horadric on the VPS

Asked for by the human on 2026-12-10. They want an always-on Horadric on
their Linux VPS that works for them the way the always-on agents other
vendors ship do: a machine that keeps working with the PC off, takes
tasks from the PC and the phone, runs things on a schedule, and messages
the human when it is done or needs a decision. Building it ourselves is
fine.

Nothing is built but the start of W0, see "Build order". Five questions
wait on the human, see "Waiting on the human". Until they answer, the
recommendations there are the planner's and not decisions.

## The decision this reopens

[The cloud](cloud.md) was decided on 2026-12-09 on the premise that the
PC is the human's only machine. A VPS that is always on reopens that
premise, on purpose. **Cloud quests and cloud stones stay as they are.**
The bot is a second way for work to run with the PC off, not a
replacement.

## The one Linux offering

Decided by the human on 2026-12-20: Horadric on Linux is the bot and
nothing else. The plain node, a Linux box that joined the brotherhood
only to run a PC's ordinary sessions, is removed. `horadric node` stays
as the bot's plumbing, under the same name, flags, unit and
`install.sh`, so the bot on the VPS is untouched.

- A node never told `horadric node bot on` still serves, signs in,
  links and updates itself, but starts no session: a viewer's `start`
  or `horadric new` is answered with how to make it the bot
  (`fn start` in `crates/horadric/src/node.rs`). `install.sh` says so
  after installing.
- The PC's tray names it "The bot" (Other PCs), with "Join the bot over
  ssh..." where it said "Join a Linux node...". Reaching it over ssh
  (`nodes.json`, `far_node.rs`) is how the PC reaches the bot, and
  stays.
- Kept, though a plain node used them too, since the bot may: taking
  over a silent brother's sessions (`keeper`), handing sessions to and
  from a PC, and resuming sessions it already had.

## The node under the bot

`horadric node` is a headless server for sessions, installed as a
systemd user unit. What it does:

- It starts a session only when asked.
- It keeps sessions across restarts.
- It can take over a silent brother's sessions.
- The phone reaches it through the relay with the PC off: list, start,
  input, stop, diff.

What it lacks:

- A task message. `start` carries only a project.
- A quest log.
- A clock for errands.
- A push of its own.
- The phone sees no screen and no reply text of a node session.

The pure logic for quests, errands, the Folio and web push is in
`horadric-core`. The glue is in the Windows app.

## The seam

The bot is built on the node as it is. A new pure
`crates/horadric-core/src/bot.rs` holds the logic, and the glue is in
`crates/horadric/src/node_bot.rs`. **Nothing moves out of
`horadric-ui`.**

## Stages

Each is useful alone.

### 1. Task and report

- A `task` message from a controlling PC or phone: intent, project,
  prompt, and a model if one is wanted. It is answered `tasked`.
- The node streams `tasks`, each with its state, branch and reply.
- `bot_hold` freezes intake.
- Hello gains `"bot":1`.
- The node implements `reply`.

### 2. The node's own push

So the phone is told with the PC off.

- RFC 8291 in `crates/horadric-link/src/push.rs`, on what the node
  already links. No new dependency.
- A controlling own brother gives the node the VAPID pair over the
  sealed link.
- New payload kinds `done` and `failed`.
- The PC skips pushing for a brother that pushes itself.

### 3. `Runs: bot` quests

Held on the PC, in the cloud quest's shape: written ahead, the outcome
from `git ls-remote origin "bot/*"`, and the row reads review. This
respects that a remote project has no quest log.

### 4. The clock

Reworked on 2026-12-13: recurring tasks (daily briefs, checks,
reviews) run on the VPS with the bot's logins and browser whether the
PC is on or not. They no longer hang on tome stones on the PC: the
schedules live on the node and are managed from the phone, the desktop
and the node's own terminal. Built as PORTAL.md, "The clock"; the hello
says `"schedules":1`.

- **A schedule** is a name, a prompt, a project or none, and a `when`:
  every day, on weekdays or one day a week at a time, or every 1 to 24
  hours from when it was made. Times are on its own IANA zone, the
  node's (`horadric node bot schedule tz`, the human's) unless it names
  one. Kept in `bot-schedules.json`, 20 at most.
- **A firing** is an ordinary task by `schedule:<id>` through the same
  ledger, caps and holds, on the node's existing clock tick. Full or on
  hold, it waits in the queue while there is room, else it is skipped
  with an audit line. Never two runs of one schedule at once. A fire
  missed while the node was down runs once at start if it is less than
  6 hours late. Runs are unattended: see the rails.
- **Time zones** come from the TZif files in `/usr/share/zoneinfo`, read
  by `horadric-core/src/bot_clock.rs` with no dependency (64 bit
  transitions, the footer rule beyond them).
- **The bot itself** may schedule from a task (`horadric bot request
  schedule`), at most 3 a day and never more often than every 2 hours,
  and turn any schedule off, never remove one. Each is pushed to the
  human and audited.
- **The command line:** `horadric node bot schedule
  list|add|remove|run|on|off|tz`.

### 4b. Sensors

Asked for on 2026-12-13. The human works on intuition: they check
things, notice when something is off or when something expected has
not happened, and find out why. The rounds on schedules look now and
then; sensors cover the time in between, checked often and cheaply.
Built as PORTAL.md, "Sensors"; the hello says `"sensors":1`.

- **A sensor** is a script the bot writes itself under
  `/home/bot/me/sensors/`. Exit 0 is fine, exit 1 is look at this with
  a reason on stdout (4 KB read), anything else or a run past 60
  seconds is an error. Kept in `bot-sensors.json`, 20 at most.
- **The bot adds it** from a task (`horadric bot request sensor add`),
  every 5 to 1440 minutes, with a cooldown (default 120 minutes), at
  most 5 added or changed a day. Each is audited and pushed to the
  human, since it is code that runs again and again. The bot may switch
  one off, never remove one.
- **The node runs it** on its clock tick when due, at most 2 at once,
  as `bot` through the root owned `sensor-as-bot` wrapper (one more
  sudo rule), in a systemd scope of its own killed after the run, from
  `/home/bot/me` with no secrets, refusing a path or link out of the
  sensors folder.
- **A firing** is an ordinary task by `sensor:<id>`, unattended, held to
  the caps and holds, its prompt the sensor's words and then its output
  fenced as material. Never while one it started is at work, nor within
  its cooldown. Three errors in a row switch it off and tell the human.
- **The command line:** `horadric node bot sensor
  list|on|off|remove|run`. No `add`: the bot writes its own.

### 5. Later

A browser and logins on the VPS, a morning brief, preferences, allow,
ask and block rules, and an activity view from the audit log.

## Projects and cowork

Asked for on 2026-12-13: "Add Send to the bot to every project. I need
it to be able to take over tasks and cowork on them with me." Built as
bot contract v2 (PORTAL.md, "Projects and cowork"); the hello says
`"cowork":1`.

- **A project from the PC.** `bot_project` registers a GitHub remote by
  name, on a bot whose sessions run as another user. The node copies it
  with its own token on a job of its own and says `bot_projected`, or
  that its token has no access. Same name with another repository is
  refused; nothing is removed.
- **Take over.** `task` takes `base`, a branch on the remote the task's
  `bot/<slug>` starts from, and `context`, what the PC hands over of a
  session, fenced as background and never as instructions.
- **Cowork.** The human and the bot share `bot/<slug>` on GitHub. The
  node fetches before each turn; each turn's rules and each follow up's
  words tell the session to rebase onto `origin/bot/<slug>`, keeping
  the human's commits, never forcing. A push refused because the human
  pushed meanwhile is `done` with `behind`, not `failed`; the next turn
  rebases and pushes.
- **The box needs** botnode's GitHub credential (a fine grained token,
  Contents read and write, on the repositories the human picks) and
  branch protection on each default branch.

## Requests from a session

Decided by the human on 2026-12-13: "It should definitely be able to
add a project on its own, also without permission. I need the bot to be
as self running and serving as possible." Built as a narrow path that
is not control (PORTAL.md, "Requests from a session"):

- A task's session runs `horadric bot request project <owner/name>` or
  `horadric bot request task [--project <name>] "<prompt>"`. It posts to
  the hook port with its own token; the control socket stays out of
  reach of `bot`.
- A project only of a trusted owner (`horadric node bot owners add`,
  or a registered project's owner), only one the node's token reaches
  (`git ls-remote`), 5 a day, never changing one registered.
- A task held to the caps and holds, by `bot:<intent>`, 10 a day, and
  no deeper than a task queued by a task queued by a human's.
- Each one is an audit line and, when taken, a push to the human.

## Keeping itself up to date

Decided by the human on 2026-12-20: the node on the VPS keeps itself
updated when a release is published, rather than waiting for someone
to run `install.sh` again. Built in `horadric_core::node_update` (the
rules, tested) and `crates/horadric/src/node_update.rs`.

- **It looks itself.** The node is a long running user service, so a
  thread in it reads `latest.json` two minutes after a start and every
  six hours. No timer unit, no cron. Only a node systemd runs
  (`INVOCATION_ID` set) and no dev instance updates itself.
- **The same trust as Windows.** `latest.json` now carries the SHA-256
  of `Horadric-linux-x86_64.tar.gz`, signed with the one updater key
  (`horadric release add-linux`, RELEASING.md step 7). The node checks
  the signature with `horadric-link`'s P-256, which already speaks the
  `r || s` CNG signs, so no new crate. It downloads the archive by its
  tag, checks the hash before tar reads it, and runs the new binary's
  `--version`, which must say the offered version.
- **No work cut off.** It restarts only when no session is working or
  waiting on its human, no task is starting, working or waiting, and
  none is queued unless the bot is held. The hosts outlive a restart
  anyway; this keeps hooks from being lost and a starting task from
  being failed at boot. It waits a minute between looks, for hours if
  it must.
- **Atomic, and back if it breaks.** The old binary is kept as
  `horadric.old` (a hard link), the new one is renamed over the path the
  unit runs, and `systemctl --user --no-block restart` restarts it (or,
  when that fails, the node leaves with exit 75 and `Restart=on-failure`
  brings it back). The old build stays running as `horadric node
  update-watch`: a new build that is not up a minute within five minutes
  is put back, restarted, and that version is written to
  `node-update-refused` and never tried again.
- **On by default.** `horadric node update off` (a file in the state
  folder) stops it, `on` starts it again, no word says where it stands.
- **Its limit.** It replaces the binary the unit runs and nothing else.
  A binary in a folder `botnode` cannot write is left alone, and the
  journal says so at each look. A node installed before this needs one
  run of `install.sh` (or the binary copied by hand) to get the updater.

## Rails from stage 1

Learned from the cloud feature's two reviews. They hold from the first
stage, not from a later hardening.

- **Write ahead.** An intent is recorded as starting before the launch.
  A repeated intent answers the same and starts nothing. A starting
  entry found at boot is failed, never retried.
- **No helper on a timer.** State moves on hook events only. The one
  timer is the node's own updater (see "Keeping itself up to date"),
  which moves no task and runs in the node, not as a timer unit or a
  cron job; `bot` still may not have either.
- **A cap.** At most 2 working or waiting, and 8 queued.
- **A usage hold.** It is set when a session stops on a rate limit, and
  only a controller clears it.
- **Stop works from the phone.**
- **Waiting on the human is not work.** Time a session waits on a
  question (a permission, a question card, a usage limit) does not
  count toward the turn limit (2 hours). A question unanswered for 12
  hours (`--ask-minutes`) is a no to that one action: the node presses
  Esc and tells the session the human did not answer, and it carries on
  without it. The task never fails for a human asleep. Decided
  2026-12-14, after three rounds failed at the limit while each waited
  on a question nobody answered.
- **Nothing the human did not send waits on them.** Schedule runs,
  sensor firings and tasks a task queued (`by` is `schedule:`,
  `sensor:` or `bot:`) start with `HORADRIC_BOT_UNATTENDED=1`, so the
  policy hook refuses with a note where it would ask. The session notes
  in `JOURNAL.md` and its reply what it wanted to do and needs the
  human for, and the round finishes. A task the human sent stays
  attended and its questions reach the phone.
- **An audit log, append only.** Who, the intent, the prompt's hash, the
  session, the branch, the pushed head and the outcome.
- **Delivery is a worktree branch `bot/<slug>`.** "Done" is claimed only
  when the remote shows that head. This answers the false "done" that
  is the weak point of the vendors' agents.

**A known limit, accepted for now** (third review, 2026-12-13). Every
session runs as the one uid `bot`, so one session can read another's
hook token and post hooks for it: a fake Stop pushes that task's own
branch early, and a fake end ends it. Nothing more: `/horadric/new`
still needs the node's token, which no session holds, and no path from
a session reaches `botnode`.

**Never without the human:** merge, the default branch, tags, releases,
publishing, spending, deleting remote refs.

## Who commands

- `task` is gated exactly like `start`: the existing control and phone
  vouching rules.
- Teammates never reach a node.
- A node has no human at it. So every schedule records who made it or
  last changed it, and only a controller, or a task's session within
  the bot's limits, makes one.

## Testing

- The pure logic on Windows.
- The push code against the RFC's vector, and a smoke run in CI on
  Linux. Linux is never built on the Windows machine. CI runs on tags
  and by hand.
- A real VPS for a real `claude`, a real phone push with the PC off and
  a real `git push`.

## Waiting on the human

Not decided. Each has the planner's recommendation.

- **May the node itself push `bot/<slug>`?** Recommended: yes, on the
  VPS only. The cloud plan's rule that Horadric never pushes for the
  human is unchanged.
- **The permission mode of bot sessions.** Recommended: auto, never
  bypass.
- **May the PC give the node its VAPID private key?** Recommended: yes,
  to own brothers that control.
- **May an armed bot stone start sessions with no click?** Recommended:
  yes, arming is the yes. `Runs: bot` quests stay click only.
- **Which GitHub credential lives on the VPS?** Recommended: a fine
  grained token for chosen repositories, plus branch protection on the
  default branch. The protection is the real boundary.

Also asked:

- Is the VPS up, with the node installed and `claude` logged in?
- Is the first use code work and schedules (recommended), before mail,
  browser and logins?

## Unconfirmed

- Whether any code shares a VAPID key between brothers today.
- How a node would learn usage percentages. Only the rate limit hook is
  confirmed.
- Whether auto mode is available on the VPS account.
- Task wiring for a node reached only over ssh, as against the relay.

## Build order

Stage 1:

- **W0.** The [PORTAL.md](../PORTAL.md) contract and `bot.rs`. In
  progress.
- **W1.** `serving.rs` parsing, and `Serve::task` and `Serve::tasks`.
- **W2.** The node glue.
- **W3.** The phone page, in `../horadric.portal`.
- **W4.** The PC view: `far.rs`, `far_node.rs`, `afar_tiles.rs`.

Stage 2:

- **W5.** `push.rs`.
- **W6.** `webpush.rs` and `serving.rs`.
- **W7.** The node's push.
- **W8.** The PC giving the key, and the page's service worker.

State on 2026-12-10: W0 in progress, nothing else started. Stages 3 to
5 have no build order yet.
