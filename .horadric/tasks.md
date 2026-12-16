# Horadric tasks

The order is the work order. Each item points at its section of
docs/PLAN.md, which has the reasoning; read it before starting.

## Animations

The small niceties that make the app feel alive, worked by one session in
order. Each one respects Windows' animation setting, costs nothing at rest,
and is written up under "The look", Motion, in docs/PLAN.md.

## Ideas

Everything in docs/IDEAS.md not yet built, asked for by the human. For each one: write its design into docs/PLAN.md first (a section under Next, with the reasoning), change its entry in IDEAS.md to say it is planned, then build it. The rule in IDEAS.md holds: the theme earns its place by making something clearer or quicker.

## Discord Activity

Rust was installed on this machine after Horadric started, so a session's shell may not find `cargo`: put `%USERPROFILE%\.cargo\bin` first on `PATH` (Git Bash: `export PATH="$HOME/.cargo/bin:$PATH"`). Commits stay local on `main`; this account cannot push, and the work goes up as one PR when the section is done.

Horadric on the human's Discord profile through Rich Presence. See "Discord Activity" under Next in docs/PLAN.md, which has the protocol, the rules and the reasoning; read it before starting. The first four run side by side in the shared tree, so commit small, stage only your own files, and keep to your own new files where you can. Only the tray quest runs a dev instance on 43118; the others test with `cargo test` or a small check of their own, never a second dev instance.

## The Runetome

Runewords as rune stones in a tile of their own. See "The Runetome" under Next in docs/PLAN.md, which has the reasoning; read it and "Runewords" under Done before starting. The two quests at the top build in parallel; the tile needs both on main.

## Runetome feedback

From the human on 2026-10-01, after using the tome.

## Orchestration

An orchestrator so quests run by the dozen without the human. See "Orchestration" in docs/PLAN.md, and read its "Decided on 2026-10-05" part before starting. The first four quests build in parallel, each in its own worktree; they touch the same files (tasks.rs, runner.rs), so merge main into your branch before you merge it back. Every quest that changes how sessions start counts claude.exe after its dev instance test.

## The caravan moves on its own

Make the app run itself when nothing is wrong and nobody watches. See "The caravan moves on its own" in docs/PLAN.md and read it whole before starting. Several of these touch crates/horadric-ui/src/warriv.rs and crates/horadric-core/src/warriv.rs, so merge main into your branch before you merge back. Every quest that starts agents counts claude.exe after its dev instance test.

## Warriv drives

Warriv runs the project alone while the human is away, and ships. See "Warriv drives" in docs/PLAN.md and read it whole, with "The caravan moves on its own" above it, before starting. No caps on quests, spend or usage: do not add any. Merge main into your branch before you merge back; these touch the same Warriv files. Every quest that starts agents counts claude.exe after its dev instance test.

## macOS

Horadric on a Mac, public and downloadable. See "macOS" in docs/PLAN.md and read it whole first. Mac code is checked here with `cargo clippy --workspace --all-targets --target aarch64-apple-darwin -- -D warnings` and tested on a real Mac in CI's macos job.

- [x] Feature: let the user and the Hireling improve the words it speaks @feature-let-the-user-and-the-hireling-68229
  The user says: "I think we also need a feature in Horetric where you and I can improve on the words we speak." Example: the spoken word "Horetric" was misspelled by the Hireling, though "Horadric" is a niche word. Let the user correct spoken words and the Hireling learn them.
  Assumed: this is about what the Hireling hears. It learns corrections into the existing dictation-words.txt via new tools hireling_word_learn and hireling_word_forget, and those spellings now bias Whisper. How the voice pronounces words is left as its own quest.
  Warriv: Not stuck: the session waits on its own two workers before committing and running quest done. No tell, per the rule on sessions waiting on their own background work.
  Warriv: Warriv: stopped again while its two workers (tools, word list) still build. Own background work, no tell.
  Warriv: Warriv: stopped a third time; tools worker done, word list worker still building. Own background work, no tell.
  Warriv: Warriv: reported unmerged (workspace check not approved), but 72451ded and merge 30558dcf are already in main. Nothing to land.
- [x] Feature: translate what the user says when they speak @feature-translate-what-the-user-says-when-68241
  The user says: "we need to like translate it when I say it." Add translation of the user's spoken words.
  Warriv: Assumed: apart from 'improve the words it speaks' (that one is vocabulary correction of what is heard, this one is translating it to another language), so no merge and no After. If both touch the same transcript step in horadric-memory, the later one merges main first. Model: sonnet
  Warriv: Stopped while its language-detection worker still runs: own work, no tell.
  Assumed: translation means Whisper's own translate task (any language to English text), a Settings switch 'Translate to English' that moves to whisper-small and Danish when needed. Hireling voice is translated too while it is on. Untried with a real mic.
  Warriv: Warriv: main already holds the work (691f4a22 and merge 6abb4dfe), the branch is gone. The unmerged report was only the unapproved workspace check. Nothing to land.
- [x] Change the hotkey that spawns the Hireling @change-the-hotkey-that-spawns-the-68253
  The user says the current hotkey Control+Alt+U is hard to press and wants an easier one. Their idea: Control+Shift+C, or something else easier. They said "I don't know, something that is easier", so pick a sensible easy combination and make it changeable.
  Warriv: Assumed: the not-merged notice is stale. Commit 707c03c1 (Ctrl+Shift+Space default chord) is already in main, so nothing to land. Only the workspace check was skipped, and quests land on cargo check -p only.
- [x] Add a hotkey to mute the Hireling, the same action as pressing the cube to disable it @add-a-hotkey-to-mute-the-hireling-the-68265
  The user says: "I need a hotkey for muting myself or something for the Hireling, the same basically the same hotkey or the action as when I press the cube to disable." So add a hotkey that does what pressing the cube to disable does: mute the Hireling's voice or listening.
  Warriv: Reported unmerged (workspace check not approved), but 3792d883 (Ctrl+Alt+Y mute) is already in main and the branch is gone: nothing to land.
- [x] Bug: voice input cut off mid-sentence, fixed only by restarting the headset @bug-voice-input-cut-off-mid-sentence-68930
  The user says they got cut off mid-sentence while speaking to the Hireling. They had to restart their headset for it to work again. Their headset was not disabled, because they could still hear a YouTube video. So the fault is likely in the Hireling's microphone capture, not the headset output. Investigate why the mic input stopped.
  Warriv: Nothing to land: commits 29fd4c15, ad001ca9 and merge 42d44607 are already in main, the branch is gone. The unapproved workspace check was the only reason it was reported.
- [x] Enable running more quests at the same time in Horadric @enable-running-more-quests-at-the-same-69195
  The user says: "In Horadric you should enable so we can do more quests at the same time." Allow several quests to run in parallel, not one at a time.
  Assumed: parallel runs (up to 16) already existed, so the fix removes what left places empty: a quest blocked on the human no longer stops the list in any mode, and a [?] quest holds a place only in review mode. Left as is: default parallel 1 for a new project (higher would make manual clicks use worktrees), the paused-session fuse, the 10 s start gap, one Warriv reviewer at a time.
  Warriv: Checked: 55182596 and merge c1f3c3db are already in main, nothing to land.
- [x] Feature: let the user teach the Hireling how to pronounce words @feature-let-the-user-teach-the-hireling-69642
  After: Feature: let the user and the Hireling improve the words it speaks
  Warriv: Assumed: not a duplicate. The running quest 'improve the words it speaks' covers what the Hireling hears (dictation-words.txt, Whisper bias) and says pronunciation is its own quest. This one is the voice output side. It keeps its After: line because it will likely reuse the word-learning store and tools that quest adds (hireling_word_learn). Model: sonnet
  Assumed: a separate pronounce-words.txt (written => said, global only, no [folder]) rather than mixing into dictation-words.txt; respellings apply to Danish sentences too, since they are mostly names; warm-up cues and CLI render are not rewritten. Not tried by ear in a dev instance.
  Warriv: Warriv: reported unmerged (workspace check not approved), but ab0df97a and merge 79d2911b are already in main. Nothing to land.
