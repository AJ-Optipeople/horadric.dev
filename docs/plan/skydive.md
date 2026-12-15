# The Hireling: a helper on your own screen that you talk to

Asked for on 2026-12-15. Something always on screen that the human can
talk or type to at any moment, and that does what they ask on their own
PC, live, where they watch it. The inspiration is ChatGPT's Skydive
([its page](https://learn.chatgpt.com/docs/features/skydive)), which
watches the screen as video, listens all the time, acts while you talk,
stops when you move the mouse and stops everything at Esc twice.

The name: in Diablo II a hireling walks beside you and acts on your
word. That is this feature. The window on screen is the orb.

Nothing is built. The file is named after the inspiration so it is easy
to find; the feature is the Hireling everywhere else.

## Decided

On 2026-12-15, by the human:

- **The human's own screen is the default.** The Hireling works through
  takeover's engine ([takeover](takeover.md)), in the programs the human
  has open. This reverses, for the Hireling only, the rule in
  [computer use](computer-use.md) that the desk is the default. The desk
  stays the choice for "work while I keep using my PC".
- **Speed is the feature.** Skydive feels live. A Horadric that takes
  20 seconds to click a button is not this feature, however correct. So
  the plan is built round measured time, and each idea to win time comes
  with the experiment that proves it.

Also on 2026-12-15, the human's answers to the open questions:

- **No glide.** Actions must feel almost instant. The Hireling acts at
  once, with at most an instant mark or flash at the target that does
  not hold the action back. See Control and safety for what keeps it
  safe.
- **Two models.** A fast model wherever it makes sense (the talker, the
  work beside the reflexes), a stronger one for hard tasks (the doer).
  Step 6 measures which fast model.
- **A faster speech model.** A new dependency for it is approved:
  Parakeet TDT 0.6B v3 on ONNX Runtime (see step 6).
- **The name stays.** The Hireling, and the orb for its window.

## What done feels like

The human presses a chord and says "reply that Thursday works". The orb
shows the words as they come. Within a second of their last word
something visibly moves: a rune on the reply button, a short spoken
"On it". The mail opens, the text goes in, and the orb asks before
Send. They nudge the mouse and it stops at once, saying where it was.

Targets, honest ones. "After speech" is from the release of the
talk key (or the last word, once open mic exists) to the event.

| What | Target | Today (estimated) |
|---|---|---|
| Something visible on the orb | under 0.2 s after speech | nothing until a session exists |
| Spoken acknowledgment, first audio | under 1.5 s after speech | no speech out at all |
| A simple command ("click Send") acted on, by reflex | under 1 s after speech | 13 to 30 s |
| A simple command that needs the model | under 4 s after speech | 13 to 30 s |
| A step of a longer task, averaged | under 2 s per action | 6 to 12 s per action |
| Stop after the human touches mouse or keys | under 50 ms, no further input sent | held Esc only, 0.6 s |

The 1 second reflex target needs the glide gone. With today's 2 second
glide nothing on the human's screen can be under 2 seconds, so the
Hireling has none (decided, see Control and safety).

Why these and not lower: a Claude round trip is about 1 to 3 seconds
even warm, and Skydive's own figures are not published. A reflex that
does not ask the model is the only way under a second, and it covers
only simple commands. Everything else aims at fewer trips, not faster
ones.

## Where the time goes today

Read off the code on 2026-12-15, not measured (step 0 measures it). The
example is "click Send" spoken through Ctrl+Alt+G, the companion's
take-over key, which is the nearest thing built.

| Stage | Today | Where | Target | Step |
|---|---|---|---|---|
| Whisper's tail after release | 0.3 to 1 s | `speech.rs`, `dictate.rs` | 0.3 s | 1 |
| Starting `claude` for the sentence | 2 to 5 s, every sentence | `App::companion_start` in `drive.rs` | 0, kept warm | 1 |
| Trail in the first prompt | up to 16,000 characters | `drive.rs` | the front window only | 1, 4 |
| Model round trips | 3 to 4 trips of 2 to 5 s: windows, snapshot, click, reply. 8 to 20 s | the model | 1 trip, or none | 3, 4, 5, 6 |
| `horadric mcp` hop and local posts | under 5 ms | `takeover.rs` | same | |
| Snapshot | 50 to 500 ms, 1 to 3 s in heavy programs, 2k to 17k tokens, never a diff | `Snap`, `walk`, `node_line` | prefetched, a diff of under 1k tokens | 4 |
| Click by name | FindAllBuildCache 0.1 to 1 s | `takeover.rs` | from the kept model, under 50 ms | 4 |
| The glide | 2 s every action | `GLIDE` in `ghost/rules.rs` | 0, none for the Hireling | 2 |
| After the click | forward 80 ms, 60 ms, hand back 50 to 200 ms, settle 400 ms, hand back again, flush up to 600 ms. 0.8 to 1.6 s | `after_action` in `takeover.rs` | until the program goes quiet, 100 to 300 ms | 2 |
| Typing | 20 characters a piece, 15 ms gaps, a fixed 120 ms, read back | `takeover.rs` | SetValue where it takes it, as now; no fixed waits | 2 |
| Hook processes per tool call | unmeasured on Windows | the CLI's hooks | measured, then decided | 0 |

Ranked, the sinks are: model round trips, the cold `claude` per
sentence, the 2 second glide, the fixed waits after an action, the size
of the snapshot and no diff, the speech tail, and the pauses in typing.

What others found agrees. In OSWorld-Human
([arXiv 2506.16042](https://arxiv.org/abs/2506.16042)) planning and
reflection calls are 75 to 94 percent of an agent's time, agents take
1.4 to 2.7 times the steps a task needs, and grouping actions took a
Calc task from 13.6 steps to 5.9. Reading the accessibility tree there
cost 3 to 26 seconds a step. Microsoft's UFO2
([arXiv 2504.14603](https://arxiv.org/abs/2504.14603)) runs several
actions per model call, checking each with a cheap look at the
control's state, and needs 51 percent fewer calls.

## The shape

Five parts, three of them built.

- **The orb** (new, `crates/horadric-ui/src/hireling/`). A small
  floating window, always on top, drawn with Direct2D like the ghost. It
  takes voice and text and shows what the Hireling hears, says and is
  about to do.
- **The talker** (new). One Folio session bound to the orb, started
  once and kept warm: the `claude` process stays alive between turns
  (`headless.rs`), and a new sentence goes in with `send_prompt`, which
  costs milliseconds. A fast model, a short prompt, few tools.
- **The doer** (an ordinary session). For a task the talker should not
  try alone, it hands over to a session on a stronger model, which shows
  on the stage as any session does and uses the same engine.
- **The engine** (built, `crates/horadric/src/takeover.rs` and
  `takeover_watch.rs`). Every action still goes through it and through
  the app's grants. The steps below make it faster; none goes round it.
- **The overlay** (built, `crates/horadric-ui/src/ghost/`). The rune's
  glide, the frame round the screens, the Thinking plate. For the
  Hireling the rune does not glide: it marks the target in the same
  instant the action lands.

### The orb

- **Summoned by a chord** (a Horadric chord in `hotkey.rs`, set in
  Settings, Keys). It shows by the pointer's monitor, in a corner clear
  of the front window. The same chord held is push-to-talk; a tap opens
  the text line.
- **Never takes the focus while it listens.** The program in front stays
  in front, so "this mail" means the mail. Typing into the orb does take
  the focus; the window in front before it is still the one meant, and
  the engine brings it forward before it acts, as it does now.
- **Shows, in order:** the words as they are heard (dictation's drafts),
  the talker's first line, the planned actions as a row of small runes,
  one lit as each is done, and a question when one is asked.
- **The Thinking plate's job, for its own session.** The plate stays for
  every other session. For the Hireling the orb is the plate: its Bypass
  moves to the orb (there is no glide slider, as the Hireling does not
  glide), so the human has one thing to look at, not two. The mark and
  the frame stay as they are.
- **Open mic is later.** Push-to-talk first. Listening all the time costs
  privacy and a CPU core for Whisper (see [dictation](dictation.md)), and
  needs the speech filter the [companion](companion.md) plan names as
  missing. It comes after push-to-talk has proved the rest.
- Runes, not glows: activity on the orb is runes cut and lit, never a
  wash of light.

## Steps

Each step ends in a number. A step whose experiment fails is changed or
dropped before the next is built on it. All experiments run on a dev
instance (`HORADRIC_DEV=1`), against Notepad, Explorer, Settings, Calc,
Edge and the new Outlook, with the human watching whenever a model
drives (an unwatched test that can start agents is forbidden).

### 0. Measure the path

**What.** Timestamps for every stage of a command into one log:
`hireling-trace.jsonl` in the state folder, one line per event, with a
turn id that runs through the app, the session host and `horadric mcp`.
Events: chord down, chord up, last draft, final text, prompt sent, first
token, first tool call, each tool's own stages (ask the app, the answer,
glide start and end, input sent, program quiet, result), reply end,
first audio. The clock is `GetSystemTimePreciseAsFileTime`, since the
stages are in three processes and a per process counter does not line
up. `horadric hireling trace [N]` prints the last N turns as a table of
gaps.

**Why.** Every number in this page today is read off the code. Each
later step claims seconds; this is how the claim is checked.

**Experiment.** The engine without a model: a fixed script of 20 clicks
and 10 typings in Notepad and Explorer, run by a test command on the dev
instance, with the glide at its default. Then 10 spoken commands with
today's Ctrl+Alt+G path, the human speaking. Also measured here: what a
Claude Code hook process costs per tool call on this PC, since every
takeover call fires them.

**Pass.** A table for both runs, every stage accounted for to within 5
percent of the total. It replaces the estimates above.

**Risk.** Small. The trace holds window names, so it lives with the
trail's rules: kept a day, never sent anywhere.

**Built** (2026-12-15), the trace and its table; the experiment is not
run yet. `horadric_core::hireling_trace` writes and joins the lines. They
hold stage names, tools and sizes, no window names or typed text, and are
kept a day. The take over's chord starts a turn; the app hands it to the
Folio it starts as `HORADRIC_TURN` (with `HORADRIC_TRACE`, the file), and
the host, claude and `horadric mcp` inherit it. A takeover call in a
session that is not traced gets a turn of its own, so the fixed script
is measured too. Marked:

- app: `chord.down`, `mic.open`, `whisper.draft`, `chord.up` or
  `chord.again`, `mic.closed`, `whisper.phrase.start` and
  `whisper.phrase` (the last one is the tail), `tidy.start` and
  `tidy.end`, `text.final`, `trail.read`, `session.start` and
  `session.started`, `hook.<event>` as each hook arrives,
  `allow.arrived`, `allow.decided` or `allow.refused`, `glide.start`
  (with its length), `glide.end` or `glide.halted`.
- host: `host.start`, `prompt.sent`, `claude.init`, `model.start`,
  `model.first_token`, `model.tool_use`, `tool_use.emitted`,
  `tool_result`, `model.stop`, `turn.end`.
- mcp: `mcp.call`, `app.ask` and `app.answer` (each op), `aim.start`
  and `aim.found`, `snapshot.start`, `snapshot.cached`, `snapshot.end`
  (bytes, elements, nodes), `input.start` and `input.sent`,
  `handed_back`, `settled`, `handed_back.again`, `watch.flush` and
  `watch.flushed`, `mcp.result` (bytes).

Corrections to the above: Horadric's hooks are HTTP posts from claude,
not processes, so the hook cost per tool call is the gap from
`tool_use.emitted` through `hook.PreToolUse` to `mcp.call`, and from
`mcp.result` through `hook.PostToolUse` to `tool_result`. Not measured
yet: first audio (there is no speech out), the test command that runs
the fixed script, and a terminal session's turn (only a Folio is
traced). A session traced keeps one turn for all its prompts; the warm
talker of step 1 needs a turn per prompt.

### 1. The orb and a warm talker

**What.** The orb window and one Folio session behind it, started when
the orb is first summoned and kept alive. A sentence becomes a
`send_prompt`, not a new session. The first prompt carries the front
window's program and title, not 16,000 characters of trail; the trail
stays one `trail_recall` away. The session starts at chord down, not at
the end of speech, the first time.

**Why.** It removes 2 to 5 seconds from every sentence and most of the
first prompt's tokens.

**Where.** `App::companion_start` in `drive.rs` shows what the session
needs; `App::start_session` with a `SessionSpec` starts it; the Folio
host keeps it (`headless.rs`). The orb's window is new, beside `ghost/`.

**Experiment.** Ten commands to a cold session and ten to the warm one,
from step 0's trace.

**Pass.** Chord up to first token under 2 s median on the warm one with
today's model, and at least 2 s less than cold.

**Risk.** A warm session holds a process and its memory all day; no
tokens are spent while it waits. The prompt cache lasts minutes, so the
first command after a long quiet pays for a fresh cache. That is
accepted; nothing is sent to keep it warm. Grants still last per
session, so a long-lived session gathers them: the orb lists what it may
operate and offers to drop them.

### 2. Cut the fixed waits

**What.** After an action, wait for the program to go quiet, not for a
fixed time: `wait_for_change` in `takeover_watch.rs` and a quiet window
(no change for 100 ms, at most 600 ms), in place of the 400 ms settle
and the second hand back in `after_action`. The Hireling's actions skip
the glide entirely: the input is sent at once, and the rune flashes at
the target in the same frame, never before it (decided, see Control and
safety). Other sessions keep the glide as it is.

**Why.** 0.8 to 1.6 s after each click is waiting by the clock, and the
2 s glide is on every action. Together they are 3 seconds an action
before any model call.

**Experiment.** Step 0's fixed script, before and after.

**Pass.** Tool start to result under 300 ms median per click with no
glide, and the changes each click reports the same as with the
fixed waits in 20 of 20 runs (a missed dialog is a failure, however
fast).

**Risk.** A program that goes quiet and then changes late (a slow
dialog) is reported as unchanged. The changes are kept by the watcher
anyway, so the next call tells them; the result says it stopped
waiting.

### 3. Do several things per call: `takeover_do`

**What.** One tool call carries a short script: up to 8 actions, each
with what it expects to see after it. "Click Reply, expect a window
whose title holds RE:", "type into Body", "press Ctrl+Enter, expect the
window gone". Rust runs them in order, checks each expectation through
the watcher (a window shown or gone, a title, a value, a name now
present) and returns at the end, or at the first surprise, with what
changed. Each action still asks the app as it does today. A risky one
stops the run there and asks; a yes goes on.

**Why.** Each model trip is 2 to 5 seconds and the trip between two
obvious actions decides nothing. UFO2 and OSWorld-Human both found
grouped actions cut calls by about half. Claude already returns several
tool calls in one reply when asked; this makes them checked, not blind.

**Where.** A new arm in `Takeover::tool` in `takeover.rs`, near the
`click` arm and `came_of`, on the same `act` path, so asking, refusals
and risk are the same code. The expectations are pure and tested in
`horadric-core`.

**Experiment.** Ten tasks of two to six actions (set Notepad's font to
14, rename a file in Explorer, turn on dark mode in Settings, a sum in
Calc, reply to a test mail without sending), run five times each, with
and without `takeover_do` offered.

**Pass.** Model calls down by at least 40 percent, time per task down by
at least 30 percent, success the same or better.

**Risk.** A wrong expectation lets an action land in a state nobody
looked at. Each action checks the one before it, a run stops at the
first surprise, and risky actions are asked each time as before. The
model writes the expectations; a script with none is refused.

### 4. The screen rides along

**What.** The engine keeps a live model of the front window for
programs the session may look at: built from one snapshot, kept current
by the watcher's events, with refs that stay the same across reads
(keyed by UI Automation's runtime id). Each tool result, and each new
sentence, carries what changed since the session last saw it, as a
short diff of the actionable elements only (buttons, fields, links,
menu items, tabs). After every action the engine reads ahead what the
diff touched, so the next call finds it ready.

**Why.** Today the model asks for a snapshot before it can click, at a
trip and up to 17k tokens each time, and click by name searches the
whole window again. With the screen already in its turn, "click Send"
is one call.

**Where.** `Snap`, `walk` and `node_line` in `takeover.rs` (stable refs,
an actionable-only mode, the diff); the watcher in `takeover_watch.rs`
feeds it. How the orb's sentence gets the latest diff is the first
design question: either the app asks the engine at chord down over the
listener the engine already polls, or a `UserPromptSubmit` hook adds
it. Step 0's hook cost decides.

**Experiment.** The same ten tasks as step 3. Count snapshot calls,
tokens in, and time.

**Pass.** No snapshot calls on 8 of 10 tasks, input tokens per turn
under 2k median, and at least 1 s less per action than step 3 alone.

**Risk.** A stale model clicks what moved. The click already reads its
target again before it lands and refuses one that is gone or covered,
and that stays. Reading ahead is reading, so it happens only where the
session may already look.

### 5. Reflexes

**What.** A small grammar for plain commands, in English and Danish:
click or press a named thing, scroll, go back, close, type a dictated
text into the focused field. When the words match it and the name
matches exactly one actionable element in step 4's model, Horadric acts
at once, without the model: the click lands, the rune flashes there, and
the talker is told after, as a line in its next turn ("done by reflex:
clicked Send in Outlook"). Anything else goes to the talker as today.

**Why.** It is the only path under a second. A large share of what one
says to such a helper is a single named click.

**Where.** The grammar and the match are pure functions in
`horadric-core` with tests. The act goes through the engine's same
path, with the app's same grant.

**Never by reflex:** a program the session may not yet operate, anything
`risk`, `key_risk` or `typed_refusal` calls risky, an elevated program,
and a name that matches twice.

**Experiment.** Fifty commands the human says in a day of real use,
recorded as text with the front window. Replay them against the
grammar offline, then live for the ones it takes.

**Pass.** It takes at least 30 percent, is wrong on none of the risky
kind and on at most 1 in 50 overall, and acts under 700 ms median after
speech.

**Risk.** A wrong click with no model to notice, and with no glide
nobody sees the aim first. Nothing risky is done by reflex, a name that
matches twice is refused, and the human's touch or a double Esc stops
whatever follows (below). A route learned from step
3's runs (program plus goal, replayed) would reach further, and is held
until reflexes have a clean month.

### 6. A fast talker, a slow doer, and a voice

**What.** The talker runs on a fast model with a short system prompt and
only the tools it needs. It says one line at once, spoken, then acts.
Hard work it hands to a doer session on a stronger model. This split is
decided (2026-12-15): fast wherever it makes sense, strong for hard
tasks. What is measured is which fast model.

Levers to measure, each on its own:

- The model: Claude Haiku 5.5 (`claude-haiku-5-5`), Sonnet 5.5
  (`claude-sonnet-5-5`) with thinking off between tools, Opus 5.5 in
  fast mode.
- A slimmer prompt and tool set: `--system-prompt`,
  `--strict-mcp-config` with only `horadric mcp`, `--allowedTools` with
  the takeover tools, `trail_recall` and the hand over.
- Starting on the first action before the reply ends:
  `--include-partial-messages` is already on, so a `takeover_do` script
  can be shown as runes as it streams in.

Voice out: Windows' own speech synthesis
(`Windows.Media.SpeechSynthesis`, OneCore voices) through the `windows`
crate already in use, a feature of it and not a new crate. The first
sentence of a reply is spoken as soon as it has arrived, the rest as it
comes. Speech stops at the human's touch, at Esc and at the talk key.
Off by a switch on the orb.

Speech in: a faster speech model than today's Whisper path, to cut the
tail after release toward 0.1 s. Decided 2026-12-15: a new dependency
for it is approved, chosen below. It is entered in
[dependencies](../dependencies.md) when it is added.

**Speech model, decided 2026-12-15.** NVIDIA Parakeet TDT 0.6B v3
([model](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3), run from
its [ONNX export](https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx))
through the `ort` crate 2.0 (rc) with the `directml` and `load-dynamic`
features. The hardware check on this PC: RTX 4070 Ti 12 GB, i7-11700K,
32 GB RAM, and no CUDA toolkit, cmake or clang. Parakeet scores about
6.3% English WER against 7.4% for Whisper large-v3 and runs roughly 20
times faster. It knows 25 languages including Danish, but is weaker
there (FLEURS 18.2% against 12.5% for Whisper turbo). DirectML runs on
any DirectX 12 GPU with no CUDA toolkit to build against, and the CPU
runs it as the fallback (the 8-bit model runs 18 to 30 times real time
on a CPU of this class). Expected from end of speech to final text:
under 0.1 s on the GPU, 0.2 to 0.4 s on the CPU. These are estimates;
step 0 measures them. Drafts can re-run every 200 ms instead of 500.

- **Shipping.** onnxruntime.dll and DirectML.dll (about 20 to 40 MB)
  ship with Horadric and load by full path from its folder, since
  System32 may hold an older onnxruntime.dll. The model (about 670 MB
  int8 or 1.2 GB fp16) is fetched on first use and pinned by hash.
- **Decoding.** TDT greedy decoding is written here (about 300 lines),
  with parakeet-rs as the reference.
- **Fallback.** The current candle Whisper path stays untouched in case
  `ort` proves unworkable.
- **Danish.** Waits on the human's OK for
  [svale-600M](https://huggingface.co/3dio-ai/svale-600M), a Danish
  fine-tune of the same model: 12.4% average on the Danish leaderboard
  against 30.4% for base Parakeet. Its licence is the NVIDIA Open Model
  License plus OpenRAIL-D (no speech synthesis, no voice biometrics). It
  needs our own ONNX export and writes lowercase without punctuation.
- **Rejected.** Candle on CUDA (needs the CUDA toolkit, NVIDIA only,
  large DLLs), whisper.cpp (a C++ build with cmake, clang and CUDA or
  Vulkan), Kyutai (English and French only), Moonshine (no Danish),
  Canary 1B v2 (4 times slower).
- **Risks.** `ort` 2.0 is a release candidate. DirectML is in
  maintenance, but Windows ML uses the same ONNX Runtime API, so moving
  later is cheap. It is native code, and goes into
  [dependencies](../dependencies.md) when implemented.

**Why.** The talker's speed is most of what is left after steps 1 to
5. A spoken line under a second and a half makes a 4 second task feel
started.

**Experiment.** The ten tasks of step 3 with each model and each lever,
five runs. Separately: text to first audio for the speech, 20 times,
with an English and a Danish voice.

**Pass.** Chord up to first token under 1 s median, success within one
task of Opus on the ten. First audio under 300 ms after its text, so
the spoken line lands under 1.5 s after speech.

**Risk.** A small model that misreads the task acts wrong quickly. Its
tools are the same guarded ones, and the hand over is cheap. Whether a
slimmer system prompt drops something Claude Code needs is part of the
experiment.

### 7. Later: reading ahead from the half-heard sentence

While the human still talks, dictation's drafts name the likely target
("...click the Send"). The engine finds it in the kept model and has
its place ready. Nothing is clicked before the sentence ends and the
command is decided. Worth it only if step 0 shows the lookup still
costs after step 4.

## Control and safety

Takeover's rules all hold but one: the Hireling has no glide. It adds
two stops in its place.

- **The human's touch hands control back.** While the Hireling acts, a
  low level mouse and keyboard hook (as `ghost/input.rs` has for Esc)
  watches for the human's own input, told apart from Horadric's by the
  injected flag Windows sets (`LLMHF_INJECTED`, `LLKHF_INJECTED`). A
  move over a few pixels, a click or a key pauses the Hireling before
  its next input: a click on its way is refused, typing stops between
  pieces, a `takeover_do` run stops at the next action. The orb says
  where it stopped; "go on" resumes. This settles the idea left in
  [takeover](takeover.md), "Left", for the Hireling.
- **Esc twice stops everything.** Two taps within 400 ms: every queued
  action refused, the run ended, speech stopped, the talker told. The
  taps still reach the program in front, since one Esc is the program's.
  The held Esc stays as it is for other sessions.
- **No glide, so these two are the safety net** (decided 2026-12-15).
  The Hireling acts at once; at most the rune flashes at the target in
  the same instant, never holding the action back. The held Esc stops a
  click during its glide, and with no glide there is no time for it. So
  the touch and the double Esc are what stop the Hireling, and both must
  work before it acts on the human's screen at all.
- **Risky actions are still confirmed before they happen.** The first
  time the Hireling operates a program it asks, as every session does.
  Risky actions are asked each time, before any input is sent. Bypass
  works as today, from the orb. Elevated programs go through the helper,
  with Windows asking.
- **The trade-off, accepted.** The human no longer sees the aim before
  an ordinary action lands, so a wrong harmless click happens and is
  then stopped, not prevented. Speed was chosen over that warning; the
  risky ones keep their question.
- **What is read is not an order.** Text from the screen reaches the
  talker marked as seen, as the trail is.

## Not doing

- **No live video to a model.** Skydive's likely shape (inference, it is
  not published) is a realtime speech and video model calling tools.
  The Hireling is Claude only, and reads the screen as UI Automation
  text, with a picture only when the text does not tell (OmniParser V2,
  0.8 s a screenshot on an RTX 4090, is a later fallback). Gemini Live
  watches at one frame a second; text events are faster and smaller.
- **No speech to speech model.** Speech in is a local model, speech out
  is Windows' own voices. Nothing of the human's voice leaves the PC.
- **Not on the desk by default.** The desk is offered for "work while I
  keep using my PC" and works as today, by screenshot and coordinates.
- **Not the companion's suggestions.** The Hireling acts when asked. It
  does not offer unasked; that is the companion's step 4.

## Others, for reference

- OpenAI's gpt-realtime calls functions without stopping the talk:
  speech goes on while a tool runs. The talker's spoken line before it
  acts is the same idea with a text model.
- Gemini Live sees the screen at one frame a second with little
  thinking. Gemini 2.5 Computer Use is browser first and took about 225
  s a task in its own reports.
- Claude's computer use is coordinate based and can return a batch of
  actions in one reply, run in order, stopping at the first failure.
  Step 3 is that, with checked expectations and UI Automation targets.
- Moonshine streams speech to text at 34 ms against Whisper tiny's 277
  ms (the maker's figures). LocalAgreement
  ([arXiv 2307.14743](https://arxiv.org/abs/2307.14743)) is what
  dictation already does.
